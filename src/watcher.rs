use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_ACTION_ADDED, FILE_ACTION_MODIFIED,
    FILE_ACTION_RENAMED_NEW_NAME, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED,
    FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    FILE_NOTIFY_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::IO::{GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::clipboard::{fnv1a_64, is_image_path};
use crate::config::{
    get_default_pictures_screenshots, get_desktop_dir, get_inbox_dir,
};
use crate::imaging::{
    dib_bytes_to_png_and_thumb, load_thumbnail_from_bytes, load_thumbnail_from_file,
    stitch_images_vertically,
};
use crate::model::ThumbBitmap;
use crate::shell_ops::{strip_unc_prefix, unique_destination};
use crate::state::normalize_path_key;

pub const WM_APP_WORKER_EVENT: u32 = WM_APP + 10;

#[derive(Debug)]
pub enum WorkerEvent {
    NewScreenshot {
        path: PathBuf,
        thumb: ThumbBitmap,
        photo_w: f32,
        photo_h: f32,
    },
    ThumbReloaded {
        path: PathBuf,
        thumb: ThumbBitmap,
        photo_w: f32,
        photo_h: f32,
    },
    StitchFinished {
        temp_png_path: PathBuf,
        dib_bytes: Vec<u8>,
    },
}

pub enum WorkerTask {
    ProcessClipboardPng(Vec<u8>),
    ProcessClipboardDib(Vec<u8>),
    LoadImageFile {
        path: PathBuf,
        move_to_inbox: bool,
    },
    StitchImages(Vec<PathBuf>),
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
    known_files: Arc<Mutex<HashSet<String>>>,
}

impl WorkerBridge {
    pub fn send_clipboard_png(&self, bytes: Vec<u8>) {
        let hash = fnv1a_64(&bytes[..bytes.len().min(65536)]) ^ (bytes.len() as u64);
        if self.is_dup_hash(hash) {
            return;
        }
        let _ = self.tx.send(WorkerTask::ProcessClipboardPng(bytes));
    }

    pub fn send_clipboard_dib(&self, bytes: Vec<u8>) {
        let hash = fnv1a_64(&bytes[..bytes.len().min(65536)]) ^ (bytes.len() as u64);
        if self.is_dup_hash(hash) {
            return;
        }
        let _ = self.tx.send(WorkerTask::ProcessClipboardDib(bytes));
    }

    pub fn check_and_mark_text_hash(&self, text: &str) -> bool {
        let hash = fnv1a_64(text.as_bytes()) ^ 0xA5A5_5A5A_u64;
        self.is_dup_hash(hash)
    }

    fn is_dup_hash(&self, hash: u64) -> bool {
        if let Ok(mut guard) = self.last_clip_hash.lock() {
            if *guard == Some(hash) {
                return true;
            }
            *guard = Some(hash);
        }
        false
    }

    pub fn load_clipboard_files(&self, files: Vec<PathBuf>) {
        for p in files {
            let key = normalize_path_key(&p);
            let is_new = self
                .known_files
                .lock()
                .map(|mut kf| kf.insert(key))
                .unwrap_or(true);
            if is_new {
                let _ = self.tx.send(WorkerTask::LoadImageFile {
                    path: p,
                    move_to_inbox: false,
                });
            }
        }
    }

    pub fn request_stitch(&self, paths: Vec<PathBuf>) {
        let _ = self.tx.send(WorkerTask::StitchImages(paths));
    }

    pub fn watch_markup(&self, path: PathBuf) {
        let _ = self.tx.send(WorkerTask::WatchMarkup(path));
    }

    pub fn recycle_files(&self, paths: Vec<PathBuf>) {
        if !paths.is_empty() {
            let _ = self.tx.send(WorkerTask::RecycleFiles(paths));
        }
    }

    pub fn drain_events(&self) -> Vec<WorkerEvent> {
        self.events
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }
}

pub struct WatcherHandle {
    pub bridge: WorkerBridge,
    stop_event: HANDLE,
    threads: Vec<JoinHandle<()>>,
}

impl WatcherHandle {
    pub fn start(
        msg_hwnd: HWND,
        watch_pictures: bool,
        watch_desktop: bool,
        inbox_mode: Arc<std::sync::atomic::AtomicBool>,
    ) -> Self {
        let (tx, rx): (Sender<WorkerTask>, Receiver<WorkerTask>) = mpsc::channel();
        let events = Arc::new(Mutex::new(Vec::new()));
        let last_clip_hash = Arc::new(Mutex::new(None));
        let known_files = Arc::new(Mutex::new(HashSet::new()));

        let inbox = get_inbox_dir();
        let pics = get_default_pictures_screenshots();
        let desktop = get_desktop_dir();

        // Seed existing files so launch does not treat old screenshots as new
        {
            let mut kf = known_files.lock().unwrap();
            for dir in [&inbox, &pics, &desktop] {
                if dir.exists() {
                    if let Ok(rd) = std::fs::read_dir(dir) {
                        for ent in rd.flatten() {
                            let p = ent.path();
                            if p.is_file() && is_image_path(&p) {
                                kf.insert(normalize_path_key(&p));
                            }
                        }
                    }
                }
            }
        }

        let stop_event = unsafe { CreateEventW(None, true, false, None).unwrap_or_default() };
        let markup_map: Arc<Mutex<HashMap<String, (SystemTime, Instant)>>> =
            Arc::new(Mutex::new(HashMap::new()));

        let bridge = WorkerBridge {
            tx: tx.clone(),
            events: events.clone(),
            last_clip_hash,
            known_files: known_files.clone(),
        };

        let mut threads = Vec::new();
        let hwnd_raw = msg_hwnd.0 as isize;

        // 1. Async processing worker thread (WIC + D2D + disk I/O)
        {
            let events_w = events.clone();
            let kf_w = known_files.clone();
            let mm_w = markup_map.clone();
            threads.push(thread::spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                }
                let post_ev = |ev: WorkerEvent| {
                    if let Ok(mut q) = events_w.lock() {
                        q.push(ev);
                    }
                    unsafe {
                        let _ = PostMessageW(
                            HWND(hwnd_raw as *mut _),
                            WM_APP_WORKER_EVENT,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                };

                while let Ok(task) = rx.recv() {
                    match task {
                        WorkerTask::Shutdown => break,
                        WorkerTask::ProcessClipboardPng(bytes) => {
                            if let Some((thumb, pw, ph)) = load_thumbnail_from_bytes(&bytes) {
                                let target = next_screenshot_path(&get_inbox_dir());
                                if std::fs::write(&target, &bytes).is_ok() {
                                    if let Ok(mut kf) = kf_w.lock() {
                                        kf.insert(normalize_path_key(&target));
                                    }
                                    post_ev(WorkerEvent::NewScreenshot {
                                        path: target,
                                        thumb,
                                        photo_w: pw,
                                        photo_h: ph,
                                    });
                                }
                            }
                        }
                        WorkerTask::ProcessClipboardDib(dib) => {
                            if let Some((png_bytes, thumb, pw, ph)) = dib_bytes_to_png_and_thumb(&dib) {
                                let target = next_screenshot_path(&get_inbox_dir());
                                if std::fs::write(&target, &png_bytes).is_ok() {
                                    if let Ok(mut kf) = kf_w.lock() {
                                        kf.insert(normalize_path_key(&target));
                                    }
                                    post_ev(WorkerEvent::NewScreenshot {
                                        path: target,
                                        thumb,
                                        photo_w: pw,
                                        photo_h: ph,
                                    });
                                }
                            }
                        }
                        WorkerTask::LoadImageFile { path, move_to_inbox } => {
                            // Give screenshot writer a moment to release file lock
                            thread::sleep(Duration::from_millis(150));
                            if !path.exists() {
                                continue;
                            }
                            let final_path = if move_to_inbox {
                                let inbox_dir = get_inbox_dir();
                                let fname = path
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("Screenshot.png");
                                let dest = unique_destination(&inbox_dir, fname);
                                let moved = if std::fs::rename(&path, &dest).is_ok() {
                                    true
                                } else if std::fs::copy(&path, &dest).is_ok() {
                                    let _ = std::fs::remove_file(&path);
                                    true
                                } else {
                                    false
                                };
                                if moved {
                                    if let Ok(mut kf) = kf_w.lock() {
                                        kf.insert(normalize_path_key(&dest));
                                    }
                                    dest
                                } else {
                                    path
                                }
                            } else {
                                path
                            };

                            if let Some((thumb, pw, ph)) = load_thumbnail_from_file(&final_path) {
                                post_ev(WorkerEvent::NewScreenshot {
                                    path: final_path,
                                    thumb,
                                    photo_w: pw,
                                    photo_h: ph,
                                });
                            }
                        }
                        WorkerTask::StitchImages(paths) => {
                            if let Some((png_bytes, dib_bytes)) =
                                stitch_images_vertically(&paths, 1080, 20, 24, 12.0)
                            {
                                let tmp_dir = std::env::temp_dir().join("ClipLine");
                                let _ = std::fs::create_dir_all(&tmp_dir);
                                let ms = SystemTime::now()
                                    .duration_since(UNIX_EPOCH)
                                    .map(|d| d.as_millis())
                                    .unwrap_or(0);
                                let out_path = tmp_dir.join(format!("ClipLine_stitch_{ms}.png"));
                                if std::fs::write(&out_path, &png_bytes).is_ok() {
                                    post_ev(WorkerEvent::StitchFinished {
                                        temp_png_path: out_path,
                                        dib_bytes,
                                    });
                                }
                            }
                        }
                        WorkerTask::WatchMarkup(path) => {
                            if let Ok(meta) = std::fs::metadata(&path) {
                                if let Ok(mtime) = meta.modified() {
                                    if let Ok(mut mm) = mm_w.lock() {
                                        mm.insert(
                                            normalize_path_key(&path),
                                            (mtime, Instant::now()),
                                        );
                                    }
                                }
                            }
                        }
                        WorkerTask::ReloadMarkupThumb(path) => {
                            thread::sleep(Duration::from_millis(120));
                            if let Some((thumb, pw, ph)) = load_thumbnail_from_file(&path) {
                                post_ev(WorkerEvent::ThumbReloaded {
                                    path,
                                    thumb,
                                    photo_w: pw,
                                    photo_h: ph,
                                });
                            }
                        }
                        WorkerTask::RecycleFiles(paths) => {
                            for p in paths {
                                let key = normalize_path_key(&p);
                                let _ = crate::shell_ops::send_to_recycle_bin(&p);
                                if let Ok(mut kf) = kf_w.lock() {
                                    kf.remove(&key);
                                }
                            }
                        }
                    }
                }

                unsafe {
                    CoUninitialize();
                }
            }));
        }

        // 2. Directory watcher threads via ReadDirectoryChangesW (0% idle CPU)
        let mut watch_dirs: Vec<(PathBuf, bool)> = vec![(inbox.clone(), false)];
        if watch_pictures && pics.exists() {
            watch_dirs.push((pics, true));
        }
        if watch_desktop && desktop.exists() {
            watch_dirs.push((desktop, true));
        }

        for (dir, is_external) in watch_dirs {
            let tx_d = tx.clone();
            let kf_d = known_files.clone();
            let mm_d = markup_map.clone();
            let stop_raw = stop_event.0 as isize;
            let inbox_flag = inbox_mode.clone();

            threads.push(thread::spawn(move || {
                watch_directory_loop(
                    dir,
                    is_external,
                    HANDLE(stop_raw as *mut _),
                    tx_d,
                    kf_d,
                    mm_d,
                    inbox_flag,
                );
            }));
        }

        Self {
            bridge,
            stop_event,
            threads,
        }
    }

    pub fn shutdown(&mut self) {
        let _ = self.bridge.tx.send(WorkerTask::Shutdown);
        unsafe {
            if !self.stop_event.is_invalid() {
                let _ = SetEvent(self.stop_event);
            }
        }
        for th in self.threads.drain(..) {
            let _ = th.join();
        }
        unsafe {
            if !self.stop_event.is_invalid() {
                let _ = CloseHandle(self.stop_event);
                self.stop_event = HANDLE::default();
            }
        }
    }
}

impl Drop for WatcherHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn next_screenshot_path(inbox: &Path) -> PathBuf {
    let ts = format_local_timestamp();
    let mut target = inbox.join(format!("Screenshot_{ts}.png"));
    let mut counter = 1usize;
    while target.exists() {
        target = inbox.join(format!("Screenshot_{ts}_{counter}.png"));
        counter += 1;
    }
    target
}

fn format_local_timestamp() -> String {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    let st = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02}_{:02}{:02}{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
    )
}

fn watch_directory_loop(
    dir: PathBuf,
    is_external: bool,
    stop_event: HANDLE,
    tx: Sender<WorkerTask>,
    known_files: Arc<Mutex<HashSet<String>>>,
    markup_map: Arc<Mutex<HashMap<String, (SystemTime, Instant)>>>,
    inbox_mode: Arc<std::sync::atomic::AtomicBool>,
) {
    let wide: Vec<u16> = strip_unc_prefix(&dir)
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let Ok(dir_handle) = CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
            None,
        ) else {
            return;
        };

        let Ok(io_event) = CreateEventW(None, false, false, None) else {
            let _ = CloseHandle(dir_handle);
            return;
        };

        let mut buf = vec![0u8; 16384];
        loop {
            let mut overlapped = OVERLAPPED {
                hEvent: io_event,
                ..Default::default()
            };
            let mut bytes_ret = 0u32;
            let ok = ReadDirectoryChangesW(
                dir_handle,
                buf.as_mut_ptr() as *mut _,
                buf.len() as u32,
                false,
                FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE,
                Some(&mut bytes_ret),
                Some(&mut overlapped),
                None,
            );
            if ok.is_err() {
                break;
            }

            let wait_handles = [stop_event, io_event];
            let wait_res = WaitForMultipleObjects(&wait_handles, false, u32::MAX);
            if wait_res == WAIT_OBJECT_0 {
                break;
            }
            if wait_res.0 != WAIT_OBJECT_0.0 + 1 {
                break;
            }

            let mut transferred = 0u32;
            if GetOverlappedResult(dir_handle, &overlapped, &mut transferred, false).is_err() {
                break;
            }
            if transferred == 0 {
                continue;
            }

            let mut offset = 0usize;
            while offset < transferred as usize {
                let info = &*(buf.as_ptr().add(offset) as *const FILE_NOTIFY_INFORMATION);
                let name_len = (info.FileNameLength as usize) / 2;
                let name_slice = std::slice::from_raw_parts(info.FileName.as_ptr(), name_len);
                let filename = String::from_utf16_lossy(name_slice);
                let full_path = dir.join(&filename);

                if is_image_path(&full_path) {
                    let key = normalize_path_key(&full_path);

                    // Check markup refresh on modify
                    if info.Action == FILE_ACTION_MODIFIED || info.Action == FILE_ACTION_RENAMED_NEW_NAME {
                        let mut reload = false;
                        if let Ok(mut mm) = markup_map.lock() {
                            // Prune expired markup watches (>15 min) so map never grows unbounded
                            let now_inst = Instant::now();
                            mm.retain(|_, (_, started)| now_inst.duration_since(*started).as_secs() < 900);
                            if let Some((prev_mtime, _)) = mm.get_mut(&key) {
                                if let Ok(meta) = std::fs::metadata(&full_path) {
                                    if let Ok(curr_mtime) = meta.modified() {
                                        if curr_mtime > *prev_mtime {
                                            *prev_mtime = curr_mtime;
                                            reload = true;
                                        }
                                    }
                                }
                            }
                        }
                        if reload {
                            let _ = tx.send(WorkerTask::ReloadMarkupThumb(full_path.clone()));
                        }
                    }

                    // Check newly added image
                    if matches!(
                        info.Action,
                        FILE_ACTION_ADDED | FILE_ACTION_RENAMED_NEW_NAME
                    ) {
                        let is_new = known_files
                            .lock()
                            .map(|mut kf| kf.insert(key))
                            .unwrap_or(false);
                        if is_new {
                            let move_flag = is_external
                                && inbox_mode.load(std::sync::atomic::Ordering::Relaxed);
                            let _ = tx.send(WorkerTask::LoadImageFile {
                                path: full_path,
                                move_to_inbox: move_flag,
                            });
                        }
                    }
                }

                if info.NextEntryOffset == 0 {
                    break;
                }
                offset += info.NextEntryOffset as usize;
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
    fn worker_recycle_files_removes_temp_file_before_shutdown() {
        let dir = std::env::temp_dir().join(format!("clipline_worker_recycle_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("worker_shot.png");
        std::fs::write(&file, b"dummy").unwrap();
        assert!(file.exists());

        let inbox_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut watcher = WatcherHandle::start(HWND::default(), false, false, inbox_flag);
        watcher.bridge.recycle_files(vec![file.clone()]);
        watcher.shutdown();

        assert!(!file.exists(), "worker thread must recycle queued file before shutdown");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
