use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use windows::core::{implement, w, Error, HRESULT};
use windows::Win32::Foundation::{
    GlobalFree, BOOL, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS,
    DV_E_FORMATETC, E_NOTIMPL, HANDLE, HGLOBAL, HWND, LPARAM, POINT, POINTL, S_OK, WPARAM,
};
use windows::Win32::Globalization::WideCharToMultiByte;
use windows::Win32::System::Com::{
    IAdviseSink, IDataObject, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA, DVASPECT_CONTENT,
    FORMATETC, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, IDropTarget, IDropTarget_Impl, ReleaseStgMedium,
    CF_DIB, CF_DIBV5, CF_HDROP, CF_TEXT, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY,
    DROPEFFECT_MOVE, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::{DragQueryFileW, SHCreateStdEnumFmtEtc, DROPFILES, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::win::{to_wide_null, HGlobalGuard};

pub const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "bmp", "webp", "gif", "tiff"];

pub fn is_image_path(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| IMAGE_EXTENSIONS.iter().any(|&ext| ext.eq_ignore_ascii_case(e)))
}

#[derive(Debug)]
pub enum ClipboardSnapshot {
    IgnoredSensitive,
    PngBytes(Vec<u8>),
    ImageFiles(Vec<PathBuf>),
    DibBytes(Vec<u8>),
    Text(String),
    Empty,
}

pub fn current_sequence_number() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

pub fn sampled_content_hash(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325 ^ (bytes.len() as u64);
    let mut chunks = bytes.chunks_exact(8);
    for c in &mut chunks {
        let w = u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]);
        hash = hash.wrapping_add(w).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(27);
    }
    for &b in chunks.remainder() { hash = (hash ^ b as u64).wrapping_mul(0x1000_0000_01b3); }
    hash ^ (hash >> 33)
}

fn open_clipboard_retry(owner: HWND) -> bool {
    unsafe {
        for _ in 0..6 {
            if OpenClipboard(owner).is_ok() { return true; }
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
        false
    }
}

fn read_hglobal_bytes(h: HANDLE) -> Option<Vec<u8>> {
    if h.is_invalid() || h.0.is_null() { return None; }
    unsafe {
        let (hg, ptr) = (HGLOBAL(h.0), GlobalLock(HGLOBAL(h.0)) as *const u8);
        if ptr.is_null() { return None; }
        let sz = GlobalSize(hg);
        let out = if sz > 0 { std::slice::from_raw_parts(ptr, sz).to_vec() } else { Vec::new() };
        let _ = GlobalUnlock(hg);
        Some(out)
    }
}

unsafe fn set_clip_bytes(fmt: u32, bytes: &[u8]) -> bool {
    let Some(guard) = HGlobalGuard::from_bytes(bytes) else { return false };
    let hg = guard.into_raw();
    if SetClipboardData(fmt, HANDLE(hg.0)).is_err() { let _ = GlobalFree(hg); false } else { true }
}

pub fn build_hdrop_bytes(paths: &[PathBuf]) -> Vec<u8> {
    let mut wide: Vec<u16> = Vec::new();
    for p in paths {
        wide.extend(p.to_string_lossy().encode_utf16());
        wide.push(0);
    }
    wide.push(0);
    let hdr_sz = std::mem::size_of::<DROPFILES>();
    let df = DROPFILES { pFiles: hdr_sz as u32, pt: POINT { x: 0, y: 0 }, fNC: BOOL(0), fWide: BOOL(1) };
    let mut out = Vec::with_capacity(hdr_sz + wide.len() * 2);
    out.extend_from_slice(unsafe { std::slice::from_raw_parts(&df as *const _ as *const u8, hdr_sz) });
    out.extend_from_slice(unsafe { std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2) });
    out
}

pub fn build_unicode_text_bytes(text: &str) -> Vec<u8> {
    let wide = to_wide_null(text);
    unsafe { std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2).to_vec() }
}

pub fn build_ansi_text_bytes(text: &str) -> Vec<u8> {
    let wide = to_wide_null(text);
    unsafe {
        let len = WideCharToMultiByte(0, 0, &wide, None, None, None);
        if len <= 0 { return vec![0]; }
        let mut out = vec![0u8; len as usize];
        WideCharToMultiByte(0, 0, &wide, Some(&mut out), None, None);
        out
    }
}

pub fn decode_utf16_bytes(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
    String::from_utf16_lossy(&units)
}

unsafe fn clip_bytes(fmt: u32) -> Option<Vec<u8>> {
    (fmt != 0 && IsClipboardFormatAvailable(fmt).is_ok())
        .then(|| GetClipboardData(fmt).ok().and_then(read_hglobal_bytes))
        .flatten()
}

unsafe fn is_sensitive_clipboard() -> bool {
    let exclude = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
    let ignore = RegisterClipboardFormatW(w!("Clipboard Viewer Ignore"));
    if (exclude != 0 && IsClipboardFormatAvailable(exclude).is_ok()) || (ignore != 0 && IsClipboardFormatAvailable(ignore).is_ok()) {
        return true;
    }
    let hist = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
    clip_bytes(hist).is_some_and(|b| b.len() >= 4 && u32::from_le_bytes([b[0], b[1], b[2], b[3]]) == 0)
}

unsafe fn extract_hdrop_image_files(hdrop: HDROP) -> Vec<PathBuf> {
    let count = DragQueryFileW(hdrop, u32::MAX, None);
    let mut files = Vec::new();
    for i in 0..count {
        let len = DragQueryFileW(hdrop, i, None);
        if len > 0 {
            let mut buf = vec![0u16; len as usize + 1];
            DragQueryFileW(hdrop, i, Some(&mut buf));
            let p = PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]));
            if p.is_file() && is_image_path(&p) { files.push(p); }
        }
    }
    files
}

pub fn read_clipboard(owner: HWND) -> ClipboardSnapshot {
    unsafe {
        if !open_clipboard_retry(owner) { return ClipboardSnapshot::Empty; }
        let res = (|| {
            if is_sensitive_clipboard() { return ClipboardSnapshot::IgnoredSensitive; }
            if let Some(bytes) = clip_bytes(RegisterClipboardFormatW(w!("PNG"))).filter(|b| b.len() > 8) {
                return ClipboardSnapshot::PngBytes(bytes);
            }
            if IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok() {
                let is_cut = clip_bytes(RegisterClipboardFormatW(w!("Preferred DropEffect")))
                    .is_some_and(|b| b.len() >= 4 && {
                        let eff = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                        (eff & DROPEFFECT_MOVE.0) != 0 && (eff & DROPEFFECT_COPY.0) == 0
                    });
                if is_cut { return ClipboardSnapshot::Empty; }
                if let Ok(h) = GetClipboardData(CF_HDROP.0 as u32) {
                    let files = extract_hdrop_image_files(HDROP(h.0));
                    if !files.is_empty() { return ClipboardSnapshot::ImageFiles(files); }
                }
            }
            for fmt in [CF_DIBV5.0 as u32, CF_DIB.0 as u32] {
                if let Some(bytes) = clip_bytes(fmt).filter(|b| b.len() >= 40) { return ClipboardSnapshot::DibBytes(bytes); }
            }
            if let Some(text) = clip_bytes(CF_UNICODETEXT.0 as u32).map(|b| decode_utf16_bytes(&b)).filter(|t| !t.trim().is_empty()) {
                return ClipboardSnapshot::Text(text);
            }
            ClipboardSnapshot::Empty
        })();
        let _ = CloseClipboard();
        res
    }
}

pub fn copy_text(owner: HWND, text: &str) -> Option<u32> {
    if !open_clipboard_retry(owner) { return None; }
    unsafe {
        let _ = EmptyClipboard();
        let _ = set_clip_bytes(CF_UNICODETEXT.0 as u32, &build_unicode_text_bytes(text));
        let _ = CloseClipboard();
        Some(GetClipboardSequenceNumber())
    }
}

pub fn copy_screenshots_to_clipboard(owner: HWND, paths: &[PathBuf], png_bytes: Option<&[u8]>, dib_bytes: Option<&[u8]>) -> Option<u32> {
    if paths.is_empty() || !open_clipboard_retry(owner) { return None; }
    unsafe {
        let _ = EmptyClipboard();
        let _ = set_clip_bytes(CF_HDROP.0 as u32, &build_hdrop_bytes(paths));
        if paths.len() == 1 {
            if let Some(png) = png_bytes {
                let png_fmt = RegisterClipboardFormatW(w!("PNG"));
                if png_fmt != 0 { let _ = set_clip_bytes(png_fmt, png); }
            }
            if let Some(dib) = dib_bytes { let _ = set_clip_bytes(CF_DIB.0 as u32, dib); }
        }
        let joined: String = paths.iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>().join("\n");
        let _ = set_clip_bytes(CF_UNICODETEXT.0 as u32, &build_unicode_text_bytes(&joined));
        let _ = CloseClipboard();
        Some(GetClipboardSequenceNumber())
    }
}

#[implement(IDropSource)]
struct ClipDropSource;

impl IDropSource_Impl for ClipDropSource_Impl {
    fn QueryContinueDrag(&self, esc: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if esc.as_bool() { DRAGDROP_S_CANCEL } else if (keys.0 & MK_LBUTTON.0) == 0 { DRAGDROP_S_DROP } else { S_OK }
    }
    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT { DRAGDROP_S_USEDEFAULTCURSORS }
}

struct FormatPayload { cf: u16, bytes: Vec<u8> }

#[implement(IDataObject)]
struct ClipDataObject { payloads: Vec<FormatPayload> }

impl ClipDataObject {
    fn find_payload(&self, pfmt: *const FORMATETC) -> Option<&FormatPayload> {
        let fmt = unsafe { pfmt.as_ref()? };
        ((fmt.tymed & TYMED_HGLOBAL.0 as u32) != 0 && fmt.dwAspect == DVASPECT_CONTENT.0)
            .then(|| self.payloads.iter().find(|p| p.cf == fmt.cfFormat))
            .flatten()
    }
}

impl IDataObject_Impl for ClipDataObject_Impl {
    fn GetData(&self, pin: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        let payload = self.find_payload(pin).ok_or_else(|| Error::from(DV_E_FORMATETC))?;
        let guard = HGlobalGuard::from_bytes(&payload.bytes).ok_or_else(Error::from_win32)?;
        Ok(STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: guard.into_raw() }, pUnkForRelease: std::mem::ManuallyDrop::new(None) })
    }
    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> windows::core::Result<()> { Err(Error::from(E_NOTIMPL)) }
    fn QueryGetData(&self, pfmt: *const FORMATETC) -> HRESULT { if self.find_payload(pfmt).is_some() { S_OK } else { DV_E_FORMATETC } }
    fn GetCanonicalFormatEtc(&self, pin: *const FORMATETC, pout: *mut FORMATETC) -> HRESULT {
        unsafe { if let (Some(i), Some(o)) = (pin.as_ref(), pout.as_mut()) { *o = *i; o.ptd = std::ptr::null_mut(); } }
        HRESULT(0x0004_0130)
    }
    fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> windows::core::Result<()> { Err(Error::from(E_NOTIMPL)) }
    fn EnumFormatEtc(&self, dir: u32) -> windows::core::Result<IEnumFORMATETC> {
        if dir != 1 { return Err(Error::from(E_NOTIMPL)); }
        let fmts: Vec<FORMATETC> = self.payloads.iter().map(|p| FORMATETC { cfFormat: p.cf, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 }).collect();
        unsafe { SHCreateStdEnumFmtEtc(&fmts) }
    }
    fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Option<&IAdviseSink>) -> windows::core::Result<u32> { Err(Error::from(E_NOTIMPL)) }
    fn DUnadvise(&self, _: u32) -> windows::core::Result<()> { Err(Error::from(E_NOTIMPL)) }
    fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> { Err(Error::from(E_NOTIMPL)) }
}

pub fn start_text_drag(text: &str) -> bool {
    run_drag(vec![
        FormatPayload { cf: CF_UNICODETEXT.0, bytes: build_unicode_text_bytes(text) },
        FormatPayload { cf: CF_TEXT.0, bytes: build_ansi_text_bytes(text) },
    ])
}

pub fn start_files_drag(paths: &[PathBuf], single_dib: Option<Vec<u8>>) -> bool {
    if paths.is_empty() { return false; }
    let joined: String = paths.iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>().join("\n");
    let mut payloads = vec![
        FormatPayload { cf: CF_HDROP.0, bytes: build_hdrop_bytes(paths) },
        FormatPayload { cf: CF_UNICODETEXT.0, bytes: build_unicode_text_bytes(&joined) },
    ];
    if paths.len() == 1 {
        if let Some(dib) = single_dib { payloads.push(FormatPayload { cf: CF_DIB.0, bytes: dib }); }
    }
    run_drag(payloads)
}

fn run_drag(payloads: Vec<FormatPayload>) -> bool {
    let (data_obj, drop_src): (IDataObject, IDropSource) = (ClipDataObject { payloads }.into(), ClipDropSource.into());
    let mut effect = DROPEFFECT(0);
    unsafe { DoDragDrop(&data_obj, &drop_src, DROPEFFECT_COPY | DROPEFFECT_MOVE, &mut effect) == DRAGDROP_S_DROP }
}

pub const WM_APP_DROP_FILES: u32 = WM_APP + 21;
pub const WM_APP_DROP_TEXT: u32 = WM_APP + 22;

#[derive(Debug)]
pub enum DropPayload { Files(Vec<PathBuf>), Text(String) }

#[implement(IDropTarget)]
pub struct PanelDropTarget { pub msg_hwnd: HWND, pub queue: Arc<Mutex<Vec<DropPayload>>> }

impl PanelDropTarget {
    const fn fmt_for(cf: u16) -> FORMATETC {
        FORMATETC { cfFormat: cf, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 }
    }
    unsafe fn has_supported(data: Option<&IDataObject>) -> bool {
        data.is_some_and(|o| o.QueryGetData(&Self::fmt_for(CF_HDROP.0)) == S_OK || o.QueryGetData(&Self::fmt_for(CF_UNICODETEXT.0)) == S_OK)
    }
    unsafe fn push_drop(&self, msg: u32, payload: DropPayload, pdweffect: *mut DROPEFFECT) {
        if let Ok(mut q) = self.queue.lock() { q.push(payload); }
        let _ = PostMessageW(self.msg_hwnd, msg, WPARAM(0), LPARAM(0));
        if !pdweffect.is_null() { *pdweffect = DROPEFFECT_COPY; }
    }
}

impl IDropTarget_Impl for PanelDropTarget_Impl {
    fn DragEnter(&self, pdataobj: Option<&IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, pdweffect: *mut DROPEFFECT) -> windows::core::Result<()> {
        unsafe { if !pdweffect.is_null() { *pdweffect = if PanelDropTarget::has_supported(pdataobj) { DROPEFFECT_COPY } else { DROPEFFECT_NONE }; } }
        Ok(())
    }
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, pdweffect: *mut DROPEFFECT) -> windows::core::Result<()> {
        unsafe { if !pdweffect.is_null() && *pdweffect == DROPEFFECT(0) { *pdweffect = DROPEFFECT_COPY; } }
        Ok(())
    }
    fn DragLeave(&self) -> windows::core::Result<()> { Ok(()) }
    fn Drop(&self, pdataobj: Option<&IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, pdweffect: *mut DROPEFFECT) -> windows::core::Result<()> {
        unsafe {
            let Some(obj) = pdataobj else { return Ok(()) };
            if let Ok(mut med) = obj.GetData(&PanelDropTarget::fmt_for(CF_HDROP.0)) {
                let files = extract_hdrop_image_files(HDROP(med.u.hGlobal.0));
                ReleaseStgMedium(&mut med);
                if !files.is_empty() { self.push_drop(WM_APP_DROP_FILES, DropPayload::Files(files), pdweffect); return Ok(()); }
            }
            if let Ok(mut med) = obj.GetData(&PanelDropTarget::fmt_for(CF_UNICODETEXT.0)) {
                if let Some(text) = read_hglobal_bytes(HANDLE(med.u.hGlobal.0)).map(|b| decode_utf16_bytes(&b)).filter(|t| !t.trim().is_empty()) {
                    self.push_drop(WM_APP_DROP_TEXT, DropPayload::Text(text), pdweffect);
                }
                ReleaseStgMedium(&mut med);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampled_hash_distinguishes_bottom_identical_4k_buffers() {
        let mut a = vec![0u8; 3840 * 2160 * 4];
        let mut b = a.clone();
        a[4_000_000] = 77;
        b[4_000_000] = 99;
        assert_ne!(sampled_content_hash(&a), sampled_content_hash(&b));
        let _ = build_ansi_text_bytes("测试中文");
        assert_eq!(decode_utf16_bytes(&build_unicode_text_bytes("hello 世界")), "hello 世界");
    }
}
