use std::f32::consts::PI;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, HWND, RECT};
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_MEMORY, SND_NODEFAULT};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::SystemInformation::GetWindowsDirectoryW;
use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Shell::{
    SHFileOperationW, SHQueryUserNotificationState, ShellExecuteW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION,
    FOF_NOERRORUI, FOF_SILENT, FO_DELETE, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
    SHFILEOPSTRUCTW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId,
    IsZoomed, GWL_STYLE, SW_SHOWNORMAL, WS_CAPTION, WS_THICKFRAME,
};

use crate::storage::get_desktop_dir;
use crate::win::{monitor_from_rect, to_wide_null};

const SHOT_TOOL_STEMS: &[&str] = &[
    "snippingtool", "screenclippinghost", "screensketch", "sharex", "snipaste",
    "pixpin", "greenshot", "lightshot", "fscapture", "faststonecapture", "flameshot",
];

pub fn strip_unc_prefix(path: &Path) -> PathBuf {
    path.to_string_lossy().strip_prefix(r"\\?\").map(PathBuf::from).unwrap_or_else(|| path.to_path_buf())
}

pub fn normalize_path_key(path: &Path) -> String {
    let s = path.to_string_lossy().to_ascii_lowercase();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}

pub fn is_in_inbox(path: &Path, inbox_dir: &Path) -> bool {
    let p_s = normalize_path_key(&std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()));
    let i_s = normalize_path_key(&std::fs::canonicalize(inbox_dir).unwrap_or_else(|_| inbox_dir.to_path_buf()));
    p_s == i_s || p_s.starts_with(&(i_s + "\\"))
}

pub fn unique_destination(folder: &Path, filename: &str) -> PathBuf {
    let p = Path::new(filename);
    let base = p.file_stem().and_then(|s| s.to_str()).unwrap_or("Screenshot");
    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("png");
    let mut candidate = folder.join(filename);
    let mut n = 2usize;
    while candidate.exists() {
        candidate = folder.join(format!("{base} ({n}).{ext}"));
        n += 1;
    }
    candidate
}

pub fn send_to_recycle_bin(path: &Path) -> bool {
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !target.exists() { return false; }
    let clean = strip_unc_prefix(&target);
    let mut p_from: Vec<u16> = clean.to_string_lossy().encode_utf16().chain([0, 0]).collect();
    let mut op = SHFILEOPSTRUCTW {
        hwnd: HWND::default(), wFunc: FO_DELETE, pFrom: PCWSTR(p_from.as_mut_ptr()), pTo: PCWSTR::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI).0 as u16,
        fAnyOperationsAborted: BOOL(0), hNameMappings: std::ptr::null_mut(), lpszProgressTitle: PCWSTR::null(),
    };
    if unsafe { SHFileOperationW(&mut op) == 0 && !op.fAnyOperationsAborted.as_bool() } { return true; }
    std::fs::remove_file(&clean).is_ok()
}

pub fn recycle_files_async(paths: Vec<PathBuf>) {
    if paths.is_empty() { return; }
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        for p in paths { let _ = send_to_recycle_bin(&p); }
        CoUninitialize();
    });
}

fn shell_verb(verb: PCWSTR, target: &str) -> isize {
    let wide = to_wide_null(target);
    unsafe { ShellExecuteW(HWND::default(), verb, PCWSTR(wide.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL).0 as isize }
}

pub fn open_file(path: &Path) {
    shell_verb(w!("open"), &strip_unc_prefix(path).to_string_lossy());
}

pub fn open_url(url: &str) {
    let t = url.trim();
    let low = t.get(..8).unwrap_or(t).to_ascii_lowercase();
    if low.starts_with("http://") || low.starts_with("https://") {
        shell_verb(w!("open"), t);
    }
}

pub fn open_for_markup(path: &Path) -> bool {
    let clean = strip_unc_prefix(path);
    if shell_verb(w!("edit"), &clean.to_string_lossy()) > 32 || Command::new("mspaint.exe").arg(&clean).spawn().is_ok() {
        return true;
    }
    open_file(&clean);
    true
}

pub fn reveal_in_explorer(path: &Path) {
    use std::os::windows::process::CommandExt;
    let arg = format!("/select,\"{}\"", strip_unc_prefix(path).display());
    let _ = Command::new("explorer.exe").raw_arg(&arg).spawn();
}

pub fn save_to_desktop(path: &Path) -> Option<PathBuf> {
    if !path.exists() {
        return None;
    }
    let target = unique_destination(&get_desktop_dir(), &path.file_name()?.to_string_lossy());
    if std::fs::rename(path, &target).is_ok() {
        return Some(target);
    }
    std::fs::copy(path, &target).ok().map(|_| {
        let _ = std::fs::remove_file(path);
        target
    })
}

pub fn is_shot_tool_stem(stem: &str) -> bool {
    let low = stem.trim().to_ascii_lowercase();
    SHOT_TOOL_STEMS.contains(&low.as_str())
}

fn fg_exe_stem(hwnd: HWND) -> String {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 { return String::new(); }
        let Ok(hp) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(hp, Default::default(), windows::core::PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(hp);
        if !ok || len == 0 { return String::new(); }
        let full = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
        Path::new(&full).file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string()
    }
}

pub fn is_screenshot_tool_active() -> bool {
    let fg = unsafe { GetForegroundWindow() };
    !fg.0.is_null() && is_shot_tool_stem(&fg_exe_stem(fg))
}

#[allow(clippy::too_many_arguments)]
pub fn decide_fullscreen(
    fg_stem: &str, fg_class: &str, is_zoomed: bool, has_frame: bool,
    quns_strict_fs: bool, fg_rect: RECT, mon_rect: RECT, same_monitor: bool,
) -> bool {
    if !same_monitor || is_shot_tool_stem(fg_stem) { return false; }
    if fg_stem.eq_ignore_ascii_case("explorer") || matches!(fg_class, "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
        return false;
    }
    if is_zoomed && has_frame { return false; }
    let covers = fg_rect.left <= mon_rect.left + 2 && fg_rect.top <= mon_rect.top + 2
        && fg_rect.right >= mon_rect.right - 2 && fg_rect.bottom >= mon_rect.bottom - 2;
    if quns_strict_fs { covers || !has_frame } else { covers && !has_frame }
}

pub fn is_fullscreen_active(self_hwnd: HWND, monitor_rect: RECT) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || fg == self_hwnd { return false; }
        let stem = fg_exe_stem(fg);
        let mut cls_buf = [0u16; 128];
        let cls_len = GetClassNameW(fg, &mut cls_buf) as usize;
        let cls = String::from_utf16_lossy(&cls_buf[..cls_len]);
        let mut r = RECT::default();
        if GetWindowRect(fg, &mut r).is_err() { return false; }
        let mon_info = monitor_from_rect(monitor_rect);
        let fg_hmon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let target_hmon = windows::Win32::Graphics::Gdi::MonitorFromRect(&mon_info.monitor, MONITOR_DEFAULTTONEAREST);
        let same_monitor = !fg_hmon.is_invalid() && fg_hmon == target_hmon;
        let style = GetWindowLongW(fg, GWL_STYLE);
        let has_frame = (style & WS_CAPTION.0 as i32) == WS_CAPTION.0 as i32 || (style & WS_THICKFRAME.0 as i32) != 0;
        let quns_strict = SHQueryUserNotificationState().is_ok_and(|q| matches!(q, QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE));
        decide_fullscreen(&stem, &cls, IsZoomed(fg).as_bool(), has_frame, quns_strict, r, mon_info.monitor, same_monitor)
    }
}

static TINK_WAV: OnceLock<Vec<u8>> = OnceLock::new();
static POP_WAV: OnceLock<Vec<u8>> = OnceLock::new();
static TRASH_FALLBACK_WAV: OnceLock<Vec<u8>> = OnceLock::new();

fn synth_samples(duration: f32, mut f: impl FnMut(f32) -> f32) -> Vec<u8> {
    let (rate, total) = (44100u32, (44100.0 * duration) as usize);
    let data_bytes = (total * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    for chunk in [b"RIFF".as_slice(), &(36 + data_bytes).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &1u16.to_le_bytes(), &rate.to_le_bytes(), &(rate * 2).to_le_bytes(), &2u16.to_le_bytes(), &16u16.to_le_bytes(), b"data", &data_bytes.to_le_bytes()] {
        out.extend_from_slice(chunk);
    }
    for i in 0..total { out.extend_from_slice(&((f(i as f32 / rate as f32) * 32767.0).clamp(-32768.0, 32767.0) as i16).to_le_bytes()); }
    out
}

fn play_mem_wav(wav: &[u8]) { unsafe { let _ = PlaySoundW(PCWSTR(wav.as_ptr() as *const u16), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT); } }

pub fn play_tink(sound_on: bool) {
    if !sound_on { return; }
    play_mem_wav(TINK_WAV.get_or_init(|| synth_samples(0.28, |t| (0.55 * (2.0 * PI * 2349.3 * t).sin() + 0.35 * (2.0 * PI * 3520.0 * t).sin()) * (-15.0 * t).exp() * 0.5)));
}

pub fn play_pop(sound_on: bool) {
    if !sound_on { return; }
    play_mem_wav(POP_WAV.get_or_init(|| synth_samples(0.14, |t| 0.85 * (2.0 * PI * (520.0 * (-32.0 * t).exp() + 110.0) * t).sin() * (-24.0 * t).exp() * 0.35)));
}

pub fn play_trash(sound_on: bool) {
    if !sound_on { return; }
    let mut buf = [0u16; 260];
    let len = unsafe { GetWindowsDirectoryW(Some(&mut buf)) } as usize;
    if len > 0 && len < buf.len() {
        let sys_wav = PathBuf::from(String::from_utf16_lossy(&buf[..len])).join("Media").join("recycle.wav");
        if sys_wav.exists() {
            let wide = to_wide_null(&sys_wav.to_string_lossy());
            if unsafe { PlaySoundW(PCWSTR(wide.as_ptr()), None, SND_FILENAME | SND_ASYNC | SND_NODEFAULT).as_bool() } {
                return;
            }
        }
    }
    play_mem_wav(TRASH_FALLBACK_WAV.get_or_init(|| {
        let mut rng = 0x1234_5678u32;
        synth_samples(0.25, |t| {
            rng ^= rng << 13; rng ^= rng >> 17; rng ^= rng << 5;
            let noise = ((rng as f32 / u32::MAX as f32) * 2.0 - 1.0) * 0.3;
            let f = 160.0 * (-10.0 * t).exp() + 60.0;
            (0.6 * (2.0 * PI * f * t).sin() + noise) * (-12.0 * t).exp() * 0.6
        })
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recycle_bin_removes_file_from_folder() {
        let dir = std::env::temp_dir().join(format!("clipline_sys_recycle_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("obsolete_shot.png");
        std::fs::write(&file, b"dummy").unwrap();
        assert!(send_to_recycle_bin(&file) && !file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recycle_bin_works_from_sta_background_thread() {
        let dir = std::env::temp_dir().join(format!("clipline_sys_sta_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("sta_shot.png");
        std::fs::write(&file, b"dummy").unwrap();
        let f2 = file.clone();
        let ok = std::thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let res = send_to_recycle_bin(&f2);
            CoUninitialize();
            res
        }).join().unwrap();
        assert!(ok && !file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wav_synthesis_valid_headers() {
        let wav = synth_samples(0.28, |t| (2.0 * PI * 440.0 * t).sin() * 0.5);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert!(wav.len() > 20000);
    }

    #[test]
    fn fullscreen_and_shot_tool_rules() {
        let mon = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        assert!(is_shot_tool_stem("PixPin"));
        assert!(!is_shot_tool_stem("Code"));
        assert!(!decide_fullscreen("chrome", "Chrome_WidgetWin_1", true, true, true, mon, mon, true));
        assert!(!decide_fullscreen("Snipaste", "Qt5QWindow", false, false, false, mon, mon, true));
        assert!(decide_fullscreen("mpv", "mpv", false, false, false, mon, mon, true));
        assert!(!decide_fullscreen("mpv", "mpv", false, false, true, mon, mon, false));
    }
}
