use std::path::{Path, PathBuf};
use std::process::Command;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, HWND, RECT};
use windows::Win32::UI::Shell::{
    SHFileOperationW, ShellExecuteW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
    FO_DELETE, SHFILEOPSTRUCTW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowLongW, GetWindowRect, GWL_STYLE, SW_SHOWNORMAL,
    WS_CAPTION,
};

use crate::config::get_desktop_dir;

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn send_to_recycle_bin(path: &Path) -> bool {
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !target.exists() {
        return false;
    }
    let clean = strip_unc_prefix(&target);
    let mut p_from: Vec<u16> = clean.to_string_lossy().encode_utf16().collect();
    p_from.push(0);
    p_from.push(0); // Double null-terminated

    let mut op = SHFILEOPSTRUCTW {
        hwnd: HWND::default(),
        wFunc: FO_DELETE,
        pFrom: PCWSTR(p_from.as_ptr()),
        pTo: PCWSTR::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI).0 as u16,
        fAnyOperationsAborted: BOOL(0),
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: PCWSTR::null(),
    };

    unsafe {
        let res = SHFileOperationW(&mut op);
        if res == 0 && !op.fAnyOperationsAborted.as_bool() {
            return true;
        }
    }
    std::fs::remove_file(&clean).is_ok()
}

pub fn recycle_files_async(paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    std::thread::spawn(move || unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        );
        for p in paths {
            let _ = send_to_recycle_bin(&p);
        }
        windows::Win32::System::Com::CoUninitialize();
    });
}

pub fn open_file(path: &Path) {
    let wide = to_wide_null(&strip_unc_prefix(path).to_string_lossy());
    unsafe {
        ShellExecuteW(
            HWND::default(),
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub fn open_url(url: &str) {
    let trimmed = url.trim();
    let lower = trimmed.get(..8).unwrap_or(trimmed).to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return;
    }
    let wide = to_wide_null(trimmed);
    unsafe {
        ShellExecuteW(
            HWND::default(),
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub fn open_for_markup(path: &Path) -> bool {
    let clean = strip_unc_prefix(path);
    let wide = to_wide_null(&clean.to_string_lossy());
    unsafe {
        let res = ShellExecuteW(
            HWND::default(),
            w!("edit"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
        if res.0 as isize > 32 {
            return true;
        }
    }
    if Command::new("mspaint.exe").arg(&clean).spawn().is_ok() {
        return true;
    }
    open_file(&clean);
    true
}

pub fn reveal_in_explorer(path: &Path) {
    let clean = strip_unc_prefix(path);
    let arg = format!("/select,\"{}\"", clean.display());
    let _ = Command::new("explorer.exe").raw_arg_compat(&arg).spawn();
}

trait RawArgExt {
    fn raw_arg_compat(&mut self, raw: &str) -> &mut Self;
}

impl RawArgExt for Command {
    fn raw_arg_compat(&mut self, raw: &str) -> &mut Self {
        use std::os::windows::process::CommandExt;
        self.raw_arg(raw)
    }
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

pub fn save_to_desktop(path: &Path) -> Option<PathBuf> {
    if !path.exists() {
        return None;
    }
    let desktop = get_desktop_dir();
    let filename = path.file_name()?.to_string_lossy().to_string();
    let target = unique_destination(&desktop, &filename);
    if std::fs::rename(path, &target).is_ok() {
        return Some(target);
    }
    if std::fs::copy(path, &target).is_ok() {
        let _ = std::fs::remove_file(path);
        return Some(target);
    }
    None
}

pub fn is_in_inbox(path: &Path, inbox_dir: &Path) -> bool {
    let p_clean = strip_unc_prefix(&std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()));
    let i_clean = strip_unc_prefix(&std::fs::canonicalize(inbox_dir).unwrap_or_else(|_| inbox_dir.to_path_buf()));
    let p_s = p_clean.to_string_lossy().to_ascii_lowercase();
    let i_s = i_clean.to_string_lossy().to_ascii_lowercase();
    p_s == i_s || p_s.starts_with(&(i_s + "\\"))
}

pub fn strip_unc_prefix(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        path.to_path_buf()
    }
}

pub fn is_fullscreen_active(self_hwnd: HWND, monitor_rect: RECT) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || fg == self_hwnd {
            return false;
        }
        let mut cls_buf = [0u16; 128];
        let len = GetClassNameW(fg, &mut cls_buf) as usize;
        let cls = String::from_utf16_lossy(&cls_buf[..len]);
        if matches!(cls.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
            return false;
        }
        let mut rect = RECT::default();
        if GetWindowRect(fg, &mut rect).is_err() {
            return false;
        }
        let style = GetWindowLongW(fg, GWL_STYLE);
        if (style & WS_CAPTION.0 as i32) == WS_CAPTION.0 as i32 {
            return false;
        }
        rect.left <= monitor_rect.left
            && rect.top <= monitor_rect.top
            && rect.right >= monitor_rect.right
            && rect.bottom >= monitor_rect.bottom
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recycle_bin_removes_file_from_folder() {
        let dir = std::env::temp_dir().join(format!("clipline_recycle_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("obsolete_shot.png");
        std::fs::write(&file, b"dummy").unwrap();
        assert!(file.exists());

        assert!(send_to_recycle_bin(&file));
        assert!(!file.exists(), "file must be removed from folder after trashing");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recycle_bin_works_from_sta_background_thread() {
        let dir = std::env::temp_dir().join(format!("clipline_recycle_sta_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("sta_shot.png");
        std::fs::write(&file, b"dummy").unwrap();
        assert!(file.exists());

        let file_clone = file.clone();
        let ok = std::thread::spawn(move || unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            );
            let res = send_to_recycle_bin(&file_clone);
            windows::Win32::System::Com::CoUninitialize();
            res
        })
        .join()
        .unwrap();

        assert!(ok);
        assert!(!file.exists(), "file must be removed from folder after STA thread trashing");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
