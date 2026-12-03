use std::path::{Path, PathBuf};
use windows::core::w;
use windows::Win32::Foundation::{BOOL, HANDLE, HGLOBAL, HWND, POINT};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
};
use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5, CF_HDROP, CF_UNICODETEXT};
use windows::Win32::UI::Shell::{DragQueryFileW, DROPFILES, HDROP};

pub const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "bmp", "webp", "gif", "tiff"];

pub fn is_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| IMAGE_EXTENSIONS.iter().any(|&ext| ext.eq_ignore_ascii_case(e)))
        .unwrap_or(false)
}

#[derive(Debug)]
pub enum ClipboardSnapshot {
    PngBytes(Vec<u8>),
    ImageFiles(Vec<PathBuf>),
    DibBytes(Vec<u8>),
    Text(String),
    Empty,
}

pub fn current_sequence_number() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

pub fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn open_clipboard_retry(owner: HWND) -> bool {
    unsafe {
        for _ in 0..6 {
            if OpenClipboard(owner).is_ok() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
        false
    }
}

unsafe fn read_hglobal_bytes(h: HANDLE) -> Option<Vec<u8>> {
    if h.is_invalid() || h.0.is_null() {
        return None;
    }
    let hg = HGLOBAL(h.0);
    let ptr = GlobalLock(hg) as *const u8;
    if ptr.is_null() {
        return None;
    }
    let size = GlobalSize(hg);
    let out = if size > 0 {
        std::slice::from_raw_parts(ptr, size).to_vec()
    } else {
        Vec::new()
    };
    let _ = GlobalUnlock(hg);
    Some(out)
}

unsafe fn alloc_global_bytes(bytes: &[u8]) -> Option<HGLOBAL> {
    let hg = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len()).ok()?;
    let ptr = GlobalLock(hg) as *mut u8;
    if ptr.is_null() {
        return None;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
    let _ = GlobalUnlock(hg);
    Some(hg)
}

pub fn build_hdrop_bytes(paths: &[PathBuf]) -> Vec<u8> {
    let mut wide_paths: Vec<u16> = Vec::new();
    for p in paths {
        wide_paths.extend(p.to_string_lossy().encode_utf16());
        wide_paths.push(0);
    }
    wide_paths.push(0); // double null terminator

    let header_size = std::mem::size_of::<DROPFILES>();
    let total_size = header_size + wide_paths.len() * 2;
    let mut out = vec![0u8; total_size];

    let df = DROPFILES {
        pFiles: header_size as u32,
        pt: POINT { x: 0, y: 0 },
        fNC: BOOL(0),
        fWide: BOOL(1),
    };
    unsafe {
        std::ptr::copy_nonoverlapping(&df as *const _ as *const u8, out.as_mut_ptr(), header_size);
        std::ptr::copy_nonoverlapping(
            wide_paths.as_ptr() as *const u8,
            out.as_mut_ptr().add(header_size),
            wide_paths.len() * 2,
        );
    }
    out
}

pub fn build_unicode_text_bytes(text: &str) -> Vec<u8> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2).to_vec() }
}

pub fn read_clipboard(owner: HWND) -> ClipboardSnapshot {
    unsafe {
        if !open_clipboard_retry(owner) {
            return ClipboardSnapshot::Empty;
        }

        let png_fmt = RegisterClipboardFormatW(w!("PNG"));
        let res = (|| {
            // 1. Registered "PNG" format (Windows Snipping Tool / WeChat often supply native PNG directly)
            if png_fmt != 0 && IsClipboardFormatAvailable(png_fmt).is_ok() {
                if let Ok(h) = GetClipboardData(png_fmt) {
                    if let Some(bytes) = read_hglobal_bytes(h) {
                        if bytes.len() > 8 {
                            return ClipboardSnapshot::PngBytes(bytes);
                        }
                    }
                }
            }

            // 2. Copied image files via CF_HDROP
            if IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok() {
                if let Ok(h) = GetClipboardData(CF_HDROP.0 as u32) {
                    let hdrop = HDROP(h.0);
                    let count = DragQueryFileW(hdrop, u32::MAX, None);
                    let mut files = Vec::new();
                    for i in 0..count {
                        let len = DragQueryFileW(hdrop, i, None);
                        if len > 0 {
                            let mut buf = vec![0u16; (len + 1) as usize];
                            DragQueryFileW(hdrop, i, Some(&mut buf));
                            let s = String::from_utf16_lossy(&buf[..len as usize]);
                            let p = PathBuf::from(s);
                            if p.is_file() && is_image_path(&p) {
                                files.push(p);
                            }
                        }
                    }
                    if !files.is_empty() {
                        return ClipboardSnapshot::ImageFiles(files);
                    }
                }
            }

            // 3. CF_DIBV5 or CF_DIB
            for fmt in [CF_DIBV5.0 as u32, CF_DIB.0 as u32] {
                if IsClipboardFormatAvailable(fmt).is_ok() {
                    if let Ok(h) = GetClipboardData(fmt) {
                        if let Some(bytes) = read_hglobal_bytes(h) {
                            if bytes.len() >= 40 {
                                return ClipboardSnapshot::DibBytes(bytes);
                            }
                        }
                    }
                }
            }

            // 4. CF_UNICODETEXT
            if IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).is_ok() {
                if let Ok(h) = GetClipboardData(CF_UNICODETEXT.0 as u32) {
                    if let Some(bytes) = read_hglobal_bytes(h) {
                        let u16_slice = std::slice::from_raw_parts(
                            bytes.as_ptr() as *const u16,
                            bytes.len() / 2,
                        );
                        let end = u16_slice.iter().position(|&c| c == 0).unwrap_or(u16_slice.len());
                        let text = String::from_utf16_lossy(&u16_slice[..end]);
                        if !text.trim().is_empty() {
                            return ClipboardSnapshot::Text(text);
                        }
                    }
                }
            }

            ClipboardSnapshot::Empty
        })();

        let _ = CloseClipboard();
        res
    }
}

pub fn copy_text(owner: HWND, text: &str) -> Option<u32> {
    if !open_clipboard_retry(owner) {
        return None;
    }
    unsafe {
        let _ = EmptyClipboard();
        let bytes = build_unicode_text_bytes(text);
        if let Some(hg) = alloc_global_bytes(&bytes) {
            let _ = SetClipboardData(CF_UNICODETEXT.0 as u32, HANDLE(hg.0));
        }
        let _ = CloseClipboard();
        Some(GetClipboardSequenceNumber())
    }
}

pub fn copy_single_screenshot(owner: HWND, path: &Path, dib_bytes: Option<&[u8]>) -> Option<u32> {
    if !open_clipboard_retry(owner) {
        return None;
    }
    unsafe {
        let _ = EmptyClipboard();
        let hdrop_bytes = build_hdrop_bytes(&[path.to_path_buf()]);
        if let Some(hg) = alloc_global_bytes(&hdrop_bytes) {
            let _ = SetClipboardData(CF_HDROP.0 as u32, HANDLE(hg.0));
        }
        let text_bytes = build_unicode_text_bytes(&path.to_string_lossy());
        if let Some(hg) = alloc_global_bytes(&text_bytes) {
            let _ = SetClipboardData(CF_UNICODETEXT.0 as u32, HANDLE(hg.0));
        }
        if let Some(dib) = dib_bytes {
            if let Some(hg) = alloc_global_bytes(dib) {
                let _ = SetClipboardData(CF_DIB.0 as u32, HANDLE(hg.0));
            }
        }
        let _ = CloseClipboard();
        Some(GetClipboardSequenceNumber())
    }
}

pub fn copy_multi_screenshots(owner: HWND, paths: &[PathBuf], single_dib: Option<&[u8]>) -> Option<u32> {
    if paths.is_empty() {
        return None;
    }
    if paths.len() == 1 {
        return copy_single_screenshot(owner, &paths[0], single_dib);
    }
    if !open_clipboard_retry(owner) {
        return None;
    }
    unsafe {
        let _ = EmptyClipboard();
        let hdrop_bytes = build_hdrop_bytes(paths);
        if let Some(hg) = alloc_global_bytes(&hdrop_bytes) {
            let _ = SetClipboardData(CF_HDROP.0 as u32, HANDLE(hg.0));
        }
        let joined: String = paths
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        let text_bytes = build_unicode_text_bytes(&joined);
        if let Some(hg) = alloc_global_bytes(&text_bytes) {
            let _ = SetClipboardData(CF_UNICODETEXT.0 as u32, HANDLE(hg.0));
        }
        let _ = CloseClipboard();
        Some(GetClipboardSequenceNumber())
    }
}

pub fn copy_stitched_image(owner: HWND, temp_png_path: &Path, dib_bytes: &[u8]) -> Option<u32> {
    if !open_clipboard_retry(owner) {
        return None;
    }
    unsafe {
        let _ = EmptyClipboard();
        if let Some(hg) = alloc_global_bytes(dib_bytes) {
            let _ = SetClipboardData(CF_DIB.0 as u32, HANDLE(hg.0));
        }
        let hdrop_bytes = build_hdrop_bytes(&[temp_png_path.to_path_buf()]);
        if let Some(hg) = alloc_global_bytes(&hdrop_bytes) {
            let _ = SetClipboardData(CF_HDROP.0 as u32, HANDLE(hg.0));
        }
        let text_bytes = build_unicode_text_bytes(&temp_png_path.to_string_lossy());
        if let Some(hg) = alloc_global_bytes(&text_bytes) {
            let _ = SetClipboardData(CF_UNICODETEXT.0 as u32, HANDLE(hg.0));
        }
        let _ = CloseClipboard();
        Some(GetClipboardSequenceNumber())
    }
}
