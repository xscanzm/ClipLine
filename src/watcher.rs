use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_ACTION_ADDED, FILE_ACTION_MODIFIED,
    FILE_ACTION_RENAMED_NEW_NAME, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED,
    FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    FILE_NOTIFY_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::imaging::{
    dib_bytes_to_png_and_thumb, image_file_to_dib_bytes, load_thumbnail_from_bytes,
    load_thumbnail_from_file, recognize_text_from_file, stitch_images, OcrError, StitchDir, ThumbLoadResult,
};
use crate::model::ThumbBitmap;
use crate::storage::{get_default_pictures_screenshots, get_desktop_dir, get_inbox_dir};
use crate::sys::{normalize_path_key, send_to_recycle_bin, strip_unc_prefix, unique_destination};
use crate::transfer::{is_image_path, sampled_content_hash};

pub const WM_APP_WORKER_EVENT: u32 = WM_APP + 10;

#[derive(Debug)]
pub enum WorkerEvent {
    NewScreenshot { path: PathBuf, thumb: ThumbBitmap, photo_w: f32, photo_h: f32, orig_w: u32, orig_h: u32 },
    ThumbReloaded { path: PathBuf, thumb: ThumbBitmap, photo_w: f32, photo_h: f32, orig_w: u32, orig_h: u32 },
    StitchFinished { temp_png_path: PathBuf, png_bytes: Vec<u8>, dib_bytes: Vec<u8> },
    ScreenshotCopyReady { card_id: String, path: PathBuf, png_bytes: Option<Vec<u8>>, dib_bytes: Option<Vec<u8>> },
    MultiScreenshotCopyReady { paths: Vec<PathBuf>, png_bytes: Option<Vec<u8>>, dib_bytes: Option<Vec<u8>> },
    OcrFinished { card_id: String, path: PathBuf, result: Result<String, OcrError> },
}

pub enum WorkerTask {
    ProcessClipboardPng(Vec<u8>),
    ProcessClipboardDib(Vec<u8>),
    LoadImageFile { path: PathBuf, move_to_inbox: bool },
    StitchImages { paths: Vec<PathBuf>, dir: StitchDir },
    PrepareSingleCopy { card_id: String, path: PathBuf },
    PrepareMultiCopy(Vec<PathBuf>),
    OcrImage { card_id: String, path: PathBuf },
    WatchMarkup(PathBuf),
    ReloadMarkupThumb(PathBuf),
    RecycleFiles(Vec<PathBuf>),
    Shutdown,
}

#[derive(Clone)]
pub struct WorkerBridge {
    tx: Sender<WorkerTask>,
    pub events: Arc<Mutex<Vec<WorkerEvent>>>,
    last_clip_hash: Arc<Mutex<Option<u64>>>,
}

impl WorkerBridge {
    fn is_dup_hash(&self, hash: u64) -> bool {
        self.last_clip_hash.lock().is_ok_and(|mut g| {
            let dup = *g == Some(hash);
            if !dup { *g = Some(hash); }
            dup
        })
    }
    pub fn send_clipboard_png(&self, bytes: Vec<u8>) {
        if !self.is_dup_hash(sampled_content_hash(&bytes) ^ 0x1111) { let _ = self.tx.send(WorkerTask::ProcessClipboardPng(bytes)); }
    }
    pub fn send_clipboard_dib(&self, bytes: Vec<u8>) {
        if !self.is_dup_hash(sampled_content_hash(&bytes) ^ 0x2222) { let _ = self.tx.send(WorkerTask::ProcessClipboardDib(bytes)); }
    }
    pub fn check_and_mark_text_hash(&self, text: &str) -> bool {
        self.is_dup_hash(sampled_content_hash(text.as_bytes()) ^ 0xA5A5_5A5A)
    }
    pub fn load_clipboard_files(&self, files: Vec<PathBuf>) {
        for p in files { let _ = self.tx.send(WorkerTask::LoadImageFile { path: p, move_to_inbox: false }); }
    }
    pub fn request_stitch(&self, paths: Vec<PathBuf>, dir: StitchDir) { let _ = self.tx.send(WorkerTask::StitchImages { paths, dir }); }
    pub fn prepare_single_copy(&self, card_id: String, path: PathBuf) { let _ = self.tx.send(WorkerTask::PrepareSingleCopy { card_id, path }); }
    pub fn prepare_multi_copy(&self, paths: Vec<PathBuf>) { let _ = self.tx.send(WorkerTask::PrepareMultiCopy(paths)); }
    pub fn request_ocr(&self, card_id: String, path: PathBuf) { let _ = self.tx.send(WorkerTask::OcrImage { card_id, path }); }
    pub fn watch_markup(&self, path: PathBuf) { let _ = self.tx.send(WorkerTask::WatchMarkup(path)); }
    pub fn recycle_files(&self, paths: Vec<PathBuf>) { if !paths.is_empty() { let _ = self.tx.send(WorkerTask::RecycleFiles(paths)); } }
    pub fn drain_events(&self) -> Vec<WorkerEvent> { self.events.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default() }
}

pub struct WatcherHandle { pub bridge: WorkerBridge, stop_event: HANDLE, threads: Vec<JoinHandle<()>> }

fn write_png_to_inbox(kf_w: &Arc<Mutex<HashSet<String>>>, png: &[u8]) -> Option<PathBuf> {
    let target = next_screenshot_path(&get_inbox_dir());
    let key = normalize_path_key(&target);
    if let Ok(mut kf) = kf_w.lock() { kf.insert(key.clone()); }
    if std::fs::write(&target, png).is_ok() {
        Some(target)
    } else {
        if let Ok(mut kf) = kf_w.lock() { kf.remove(&key); }
        None
    }
}

struct DirWatchCtx {
    dir: PathBuf,
    is_external: bool,
    enabled_flag: Arc<AtomicBool>,
    stop_event_raw: usize,
    tx: Sender<WorkerTask>,
    known_files: Arc<Mutex<HashSet<String>>>,
    markup_map: Arc<Mutex<HashMap<String, (SystemTime, Instant)>>>,
    inbox_mode: Arc<AtomicBool>,
}

impl WatcherHandle {
    pub fn start(msg_hwnd: HWND, watch_pictures: Arc<AtomicBool>, watch_desktop: Arc<AtomicBool>, inbox_mode: Arc<AtomicBool>) -> Self {
        let (tx, rx): (Sender<WorkerTask>, Receiver<WorkerTask>) = mpsc::channel();
        let (events, last_clip_hash, known_files) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(None)), Arc::new(Mutex::new(HashSet::new())));
        let (inbox, pics, desktop) = (get_inbox_dir(), get_default_pictures_screenshots(), get_desktop_dir());
        if let Ok(mut kf) = known_files.lock() {
            for dir in [&inbox, &pics, &desktop] {
                if let Ok(rd) = std::fs::read_dir(dir) {
                    for p in rd.flatten().map(|e| e.path()).filter(|p| p.is_file() && is_image_path(p)) {
                        kf.insert(normalize_path_key(&p));
                    }
                }
            }
        }
        cleanup_old_stitch_temp_files();

        let stop_event = unsafe { CreateEventW(None, true, false, None).unwrap_or_default() };
        let markup_map: Arc<Mutex<HashMap<String, (SystemTime, Instant)>>> = Arc::new(Mutex::new(HashMap::new()));
        let bridge = WorkerBridge { tx: tx.clone(), events: events.clone(), last_clip_hash };
        let (hwnd_raw, kf_w, mm_w) = (msg_hwnd.0 as isize, known_files.clone(), markup_map.clone());
        let mut threads = vec![thread::spawn(move || {
            unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
            let post_ev = |ev: WorkerEvent| {
                if let Ok(mut q) = events.lock() { q.push(ev); }
                unsafe { let _ = PostMessageW(HWND(hwnd_raw as *mut _), WM_APP_WORKER_EVENT, WPARAM(0), LPARAM(0)); }
            };
            let post_shot = |path, (thumb, pw, ph, ow, oh), reload| {
                post_ev(if reload { WorkerEvent::ThumbReloaded { path, thumb, photo_w: pw, photo_h: ph, orig_w: ow, orig_h: oh } }
                    else { WorkerEvent::NewScreenshot { path, thumb, photo_w: pw, photo_h: ph, orig_w: ow, orig_h: oh } });
            };
            while let Ok(task) = rx.recv() {
                match task {
                    WorkerTask::Shutdown => break,
                    WorkerTask::ProcessClipboardPng(bytes) => if let Some(res) = load_thumbnail_from_bytes(&bytes) {
                        if let Some(path) = write_png_to_inbox(&kf_w, &bytes) { post_shot(path, res, false); }
                    },
                    WorkerTask::ProcessClipboardDib(dib) => if let Some((png, res)) = dib_bytes_to_png_and_thumb(&dib) {
                        if let Some(path) = write_png_to_inbox(&kf_w, &png) { post_shot(path, res, false); }
                    },
                    WorkerTask::LoadImageFile { path, move_to_inbox } => if let Some((path, res)) = load_external_image_with_backoff(&path, move_to_inbox, &kf_w) {
                        post_shot(path, res, false);
                    },
                    WorkerTask::StitchImages { paths, dir } => if let Some((png_bytes, dib_bytes)) = stitch_images(&paths, dir, 1080, 20, 24, 12.0) {
                        let tmp_dir = std::env::temp_dir().join("ClipLine");
                        let _ = std::fs::create_dir_all(&tmp_dir);
                        let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
                        let out = tmp_dir.join(format!("ClipLine_stitch_{ms}.png"));
                        if std::fs::write(&out, &png_bytes).is_ok() { post_ev(WorkerEvent::StitchFinished { temp_png_path: out, png_bytes, dib_bytes }); }
                    },
                    WorkerTask::PrepareSingleCopy { card_id, path } => post_ev(WorkerEvent::ScreenshotCopyReady { card_id, png_bytes: std::fs::read(&path).ok(), dib_bytes: image_file_to_dib_bytes(&path), path }),
                    WorkerTask::PrepareMultiCopy(paths) => {
                        let (png_bytes, dib_bytes) = if paths.len() == 1 { (std::fs::read(&paths[0]).ok(), image_file_to_dib_bytes(&paths[0])) } else { (None, None) };
                        post_ev(WorkerEvent::MultiScreenshotCopyReady { paths, png_bytes, dib_bytes });
                    }
                    WorkerTask::OcrImage { card_id, path } => post_ev(WorkerEvent::OcrFinished { card_id, result: recognize_text_from_file(&path), path }),
                    WorkerTask::WatchMarkup(path) => if let Ok(mt) = std::fs::metadata(&path).and_then(|m| m.modified()) {
                        if let Ok(mut mm) = mm_w.lock() { mm.insert(normalize_path_key(&path), (mt, Instant::now())); }
                    },
                    WorkerTask::ReloadMarkupThumb(path) => {
                        thread::sleep(Duration::from_millis(120));
                        if let Some(res) = load_thumbnail_from_file(&path) { post_shot(path, res, true); }
                    }
                    WorkerTask::RecycleFiles(paths) => for p in paths {
                        let key = normalize_path_key(&p);
                        let _ = send_to_recycle_bin(&p);
                        if let Ok(mut kf) = kf_w.lock() { kf.remove(&key); }
                    },
                }
            }
            unsafe { CoUninitialize(); }
        })];

        let always_on = Arc::new(AtomicBool::new(true));
        for (dir, is_external, enabled_flag) in [(inbox, false, always_on), (pics, true, watch_pictures), (desktop, true, watch_desktop)] {
            let ctx = DirWatchCtx {
                dir, is_external, enabled_flag,
                stop_event_raw: stop_event.0 as usize, tx: tx.clone(), known_files: known_files.clone(),
                markup_map: markup_map.clone(), inbox_mode: inbox_mode.clone(),
            };
            threads.push(thread::spawn(move || watch_directory_loop(ctx)));
        }
        Self { bridge, stop_event, threads }
    }

    pub fn shutdown(&mut self) {
        let _ = self.bridge.tx.send(WorkerTask::Shutdown);
        unsafe {
            if !self.stop_event.is_invalid() { let _ = SetEvent(self.stop_event); }
        }
        for th in self.threads.drain(..) { let _ = th.join(); }
        unsafe {
            if !self.stop_event.is_invalid() {
                let _ = CloseHandle(self.stop_event);
                self.stop_event = HANDLE::default();
            }
        }
    }
}

impl Drop for WatcherHandle { fn drop(&mut self) { self.shutdown(); } }

fn load_external_image_with_backoff(path: &Path, move_to_inbox: bool, kf_w: &Arc<Mutex<HashSet<String>>>) -> Option<(PathBuf, ThumbLoadResult)> {
    let mut loaded = None;
    for wait_ms in [50u64, 100, 200, 400] {
        thread::sleep(Duration::from_millis(wait_ms));
        if path.exists() {
            if let Some(res) = load_thumbnail_from_file(path) { loaded = Some(res); break; }
        }
    }
    let thumb_res = loaded?;
    let final_path = if move_to_inbox {
        let dest = unique_destination(&get_inbox_dir(), path.file_name().and_then(|n| n.to_str()).unwrap_or("Screenshot.png"));
        let key = normalize_path_key(&dest);
        if let Ok(mut kf) = kf_w.lock() { kf.insert(key.clone()); }
        if std::fs::rename(path, &dest).is_ok() || (std::fs::copy(path, &dest).is_ok() && std::fs::remove_file(path).is_ok()) {
            dest
        } else {
            if let Ok(mut kf) = kf_w.lock() { kf.remove(&key); }
            path.to_path_buf()
        }
    } else {
        path.to_path_buf()
    };
    Some((final_path, thumb_res))
}

fn cleanup_old_stitch_temp_files() {
    let Ok(rd) = std::fs::read_dir(std::env::temp_dir().join("ClipLine")) else { return };
    let now = SystemTime::now();
    for ent in rd.flatten() {
        let p = ent.path();
        if p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("ClipLine_stitch_"))
            && ent.metadata().and_then(|m| m.modified()).is_ok_and(|mt| now.duration_since(mt).unwrap_or_default().as_secs() > 3600)
        {
            let _ = std::fs::remove_file(&p);
        }
    }
}

fn next_screenshot_path(inbox: &Path) -> PathBuf {
    let st = unsafe { GetLocalTime() };
    let ts = format!("{:04}-{:02}-{:02}_{:02}{:02}{:02}", st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond);
    let mut target = inbox.join(format!("Screenshot_{ts}.png"));
    let mut counter = 1usize;
    while target.exists() { target = inbox.join(format!("Screenshot_{ts}_{counter}.png")); counter += 1; }
    target
}

fn watch_directory_loop(c: DirWatchCtx) {
    if !c.dir.exists() { return; }
    let wide: Vec<u16> = strip_unc_prefix(&c.dir).to_string_lossy().encode_utf16().chain([0]).collect();
    unsafe {
        let Ok(dir_handle) = CreateFileW(PCWSTR(wide.as_ptr()), FILE_LIST_DIRECTORY.0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED, None) else { return };
        let Ok(io_event) = CreateEventW(None, false, false, None) else { let _ = CloseHandle(dir_handle); return; };
        let mut buf = vec![0u32; 4096];
        loop {
            let mut ov = OVERLAPPED { hEvent: io_event, ..Default::default() };
            let mut bytes_ret = 0u32;
            if ReadDirectoryChangesW(dir_handle, buf.as_mut_ptr() as *mut _, (buf.len() * 4) as u32, false, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE, Some(&mut bytes_ret), Some(&mut ov), None).is_err() {
                break;
            }
            if WaitForMultipleObjects(&[HANDLE(c.stop_event_raw as *mut _), io_event], false, u32::MAX).0 != WAIT_OBJECT_0.0 + 1 {
                // Cancel pending IRP and wait synchronously so the kernel never writes into popped stack `ov`
                let _ = CancelIoEx(dir_handle, Some(&ov));
                let mut dummy = 0u32;
                let _ = GetOverlappedResult(dir_handle, &ov, &mut dummy, true);
                break;
            }
            let mut transferred = 0u32;
            if GetOverlappedResult(dir_handle, &ov, &mut transferred, false).is_err() || transferred == 0 { continue; }
            let raw = std::slice::from_raw_parts(buf.as_ptr() as *const u8, transferred as usize);
            let mut off = 0usize;
            while off + std::mem::size_of::<FILE_NOTIFY_INFORMATION>() <= raw.len() {
                let info = &*(raw.as_ptr().add(off) as *const FILE_NOTIFY_INFORMATION);
                let name_off = off + std::mem::offset_of!(FILE_NOTIFY_INFORMATION, FileName);
                let name_bytes = info.FileNameLength as usize;
                if name_off + name_bytes > raw.len() { break; }
                let full_path = c.dir.join(String::from_utf16_lossy(std::slice::from_raw_parts(info.FileName.as_ptr(), name_bytes / 2)));
                if is_image_path(&full_path) {
                    let key = normalize_path_key(&full_path);
                    if matches!(info.Action, FILE_ACTION_MODIFIED | FILE_ACTION_RENAMED_NEW_NAME) {
                        let mut reload = false;
                        if let Ok(mut mm) = c.markup_map.lock() {
                            let now_i = Instant::now();
                            mm.retain(|_, (_, st)| now_i.duration_since(*st).as_secs() < 900);
                            if let Some((prev, _)) = mm.get_mut(&key) {
                                if let Ok(mt) = std::fs::metadata(&full_path).and_then(|m| m.modified()) {
                                    if mt > *prev { *prev = mt; reload = true; }
                                }
                            }
                        }
                        if reload { let _ = c.tx.send(WorkerTask::ReloadMarkupThumb(full_path.clone())); }
                    }
                    if c.enabled_flag.load(Ordering::Relaxed)
                        && matches!(info.Action, FILE_ACTION_ADDED | FILE_ACTION_RENAMED_NEW_NAME)
                        && c.known_files.lock().is_ok_and(|mut kf| kf.insert(key))
                    {
                        let _ = c.tx.send(WorkerTask::LoadImageFile { path: full_path, move_to_inbox: c.is_external && c.inbox_mode.load(Ordering::Relaxed) });
                    }
                }
                if info.NextEntryOffset == 0 { break; }
                let next = off.saturating_add(info.NextEntryOffset as usize);
                if next <= off { break; }
                off = next;
            }
        }
        let _ = CloseHandle(io_event);
        let _ = CloseHandle(dir_handle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_recycle_files_and_clean_overlapped_shutdown() {
        let dir = std::env::temp_dir().join(format!("clipline_wkr_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("worker_shot.png");
        std::fs::write(&file, b"dummy").unwrap();

        let flag = Arc::new(AtomicBool::new(false));
        let mut watcher = WatcherHandle::start(HWND::default(), flag.clone(), flag.clone(), flag);
        watcher.bridge.recycle_files(vec![file.clone()]);
        watcher.shutdown();

        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clipboard_files_never_move_source_even_when_inbox_mode_enabled() {
        unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
        let dir = std::env::temp_dir().join(format!("clipline_clipref_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src_png = dir.join("source_photo.png");
        let png = crate::imaging::encode_bgra_buffer_to_png(4, 4, &[200u8; 4 * 4 * 4]).unwrap();
        std::fs::write(&src_png, &png).unwrap();

        let (off, inbox_on) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(true)));
        let mut watcher = WatcherHandle::start(HWND::default(), off.clone(), off, inbox_on);
        let poll_shot = || -> Option<PathBuf> {
            for _ in 0..100 {
                for ev in watcher.bridge.drain_events() {
                    if let WorkerEvent::NewScreenshot { path, .. } = ev { return Some(path); }
                }
                thread::sleep(Duration::from_millis(20));
            }
            None
        };

        watcher.bridge.load_clipboard_files(vec![src_png.clone()]);
        let path1 = poll_shot().expect("first copied image event");
        assert!(src_png.exists(), "source image must remain in place");
        assert_eq!(normalize_path_key(&path1), normalize_path_key(&src_png));

        watcher.bridge.load_clipboard_files(vec![src_png.clone()]);
        let path2 = poll_shot().expect("re-copied image event");
        assert!(src_png.exists(), "source image must remain intact after re-copy");
        assert_eq!(normalize_path_key(&path2), normalize_path_key(&src_png));

        watcher.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
        unsafe { CoUninitialize(); }
    }
}
