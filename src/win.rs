use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use windows::core::{w, GUID, IUnknown, Interface, PCWSTR};
use windows::Foundation::Numerics::Vector2;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionGeometricClip, CompositionRoundedRectangleGeometry, Compositor, ContainerVisual,
    SpriteVisual,
};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_SINGLETHREADED};
use windows::Win32::Foundation::{
    GlobalFree, COLORREF, HGLOBAL, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, ID2D1Factory, ID2D1Layer, ID2D1SolidColorBrush,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, GetMonitorInfoW,
    GetSysColorBrush, InvalidateRect, MonitorFromPoint, MonitorFromRect, SelectObject, SetBkMode,
    SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, COLOR_BTNFACE, DEFAULT_CHARSET, DEFAULT_PITCH,
    DIB_RGB_COLORS, FF_DONTCARE, FW_NORMAL, FW_SEMIBOLD, HBITMAP, HDC, HFONT, HGDIOBJ, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT};
use windows::Win32::System::Registry::{RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY_CURRENT_USER, KEY_READ, REG_DWORD};
use windows::Win32::UI::Controls::{EM_SETLIMITTEXT, EM_SETSEL};
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::Shell::SHGetKnownFolderPath;
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, DispatchMessageW, GetClientRect, GetCursorPos, GetDlgItem, GetMessageW,
    GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    IsDialogMessageW, IsWindow, LoadCursorW, LoadIconW, MessageBoxW, PostMessageW, PostQuitMessage,
    RegisterClassExW, SendMessageW, SetForegroundWindow, SetWindowDisplayAffinity,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, TrackPopupMenuEx, TranslateMessage,
    UpdateLayeredWindow, BN_CLICKED, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CBS_DROPDOWNLIST,
    CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CREATESTRUCTW, ES_AUTOHSCROLL, ES_NUMBER,
    GWLP_USERDATA, GW_HWNDNEXT, HMENU, HTTRANSPARENT, HWND_NOTOPMOST, HWND_TOPMOST, IDCANCEL,
    IDC_ARROW, IDI_APPLICATION, IDOK, MB_ICONWARNING, MB_OK, MENU_ITEM_FLAGS, MESSAGEBOX_RESULT,
    MESSAGEBOX_STYLE, MF_CHECKED, MF_DISABLED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING,
    MF_UNCHECKED, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SW_SHOWNORMAL, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, ULW_ALPHA, WDA_NONE,
    WINDOW_DISPLAY_AFFINITY, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_CREATE,
    WM_CTLCOLORSTATIC, WM_NCHITTEST, WM_NULL, WM_QUIT, WM_SETFONT, WNDCLASSEXW, WNDCLASS_STYLES,
    WNDPROC, WS_CAPTION, WS_CHILD, WS_EX_CLIENTEDGE, WS_EX_DLGMODALFRAME, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

use crate::i18n::t;
use crate::storage::{MAX_AUTO_CLEAR_HOURS, MIN_AUTO_CLEAR_HOURS};

pub fn to_wide(s: &str) -> Vec<u16> { s.encode_utf16().collect() }
pub fn to_wide_null(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }
pub fn fill_wide_buf(dst: &mut [u16], text: &str) {
    dst.fill(0);
    for (i, ch) in text.encode_utf16().take(dst.len().saturating_sub(1)).enumerate() { dst[i] = ch; }
}

pub unsafe fn read_window_text(hwnd: HWND) -> String {
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 { return String::new(); }
    let mut buf = vec![0u16; len as usize + 1];
    let copied = GetWindowTextW(hwnd, &mut buf) as usize;
    String::from_utf16_lossy(&buf[..copied])
}

#[inline] pub unsafe fn stash_create_userdata(hwnd: HWND, lparam: LPARAM) {
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&*(lparam.0 as *const CREATESTRUCTW)).lpCreateParams as isize);
}
#[inline] pub unsafe fn get_userdata<'a, T>(hwnd: HWND) -> Option<&'a T> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const T;
    (!ptr.is_null()).then(|| &*ptr)
}
#[inline] pub fn is_key_down(vk: u16) -> bool { unsafe { (GetKeyState(vk as i32) as u16 & 0x8000) != 0 } }
#[inline] pub fn lparam_pt(lp: LPARAM) -> POINT { POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 } }
#[inline] pub unsafe fn client_rect(hwnd: HWND) -> RECT { let mut rc = RECT::default(); let _ = GetClientRect(hwnd, &mut rc); rc }
#[inline] pub unsafe fn window_rect(hwnd: HWND) -> Option<RECT> { let mut rc = RECT::default(); GetWindowRect(hwnd, &mut rc).ok().map(|_| rc) }
#[inline] pub unsafe fn invalidate(hwnd: HWND, erase: bool) { let _ = InvalidateRect(hwnd, None, erase); }
#[inline] pub unsafe fn post_close(hwnd: HWND) { let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0)); }
#[inline] pub unsafe fn show_fg(hwnd: HWND) { let _ = ShowWindow(hwnd, SW_SHOWNORMAL); let _ = SetForegroundWindow(hwnd); }

pub unsafe fn msg_box(owner: Option<HWND>, title: &str, body: &str, flags: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let (tw, bw) = (to_wide_null(title), to_wide_null(body));
    MessageBoxW(owner.unwrap_or_default(), PCWSTR(bw.as_ptr()), PCWSTR(tw.as_ptr()), flags)
}

pub fn track_mouse_leave(hwnd: HWND) {
    let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
    unsafe { let _ = TrackMouseEvent(&mut tme); }
}

pub unsafe fn create_dc_rt(d2d: &ID2D1Factory, dpi: f32) -> windows::core::Result<(ID2D1DCRenderTarget, ID2D1SolidColorBrush)> {
    let props = D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: dpi, dpiY: dpi, ..Default::default()
    };
    let rt = d2d.CreateDCRenderTarget(&props)?;
    rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    let solid = rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }, None)?;
    Ok((rt, solid))
}

pub struct HGlobalGuard(HGLOBAL);
impl HGlobalGuard {
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        unsafe {
            let hg = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len()).ok()?;
            let ptr = GlobalLock(hg) as *mut u8;
            if ptr.is_null() { let _ = GlobalFree(hg); return None; }
            if !bytes.is_empty() { std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len()); }
            let _ = GlobalUnlock(hg);
            Some(Self(hg))
        }
    }
    pub fn into_raw(self) -> HGLOBAL { let hg = self.0; std::mem::forget(self); hg }
}
impl Drop for HGlobalGuard { fn drop(&mut self) { if !self.0.is_invalid() { unsafe { let _ = GlobalFree(self.0); } } } }

#[derive(Debug, Clone, Copy)]
pub struct MonitorInfo { pub monitor: RECT, pub work: RECT, pub dpi: f32 }
impl Default for MonitorInfo {
    fn default() -> Self {
        Self { monitor: RECT { left: 0, top: 0, right: 1920, bottom: 1080 }, work: RECT { left: 0, top: 0, right: 1920, bottom: 1040 }, dpi: 96.0 }
    }
}
impl MonitorInfo {
    #[inline] pub fn scale(&self) -> f32 { (self.dpi / 96.0).max(1.0) }
    pub fn clamp_rect(&self, x: i32, y: i32, w: i32, h: i32) -> [i32; 4] {
        let w = w.min((self.work.right - self.work.left).max(120));
        let h = h.min((self.work.bottom - self.work.top).max(60));
        [x.clamp(self.work.left, (self.work.right - w).max(self.work.left)), y.clamp(self.work.top, (self.work.bottom - h).max(self.work.top)), w, h]
    }
}

unsafe fn query_hmon(hmon: windows::Win32::Graphics::Gdi::HMONITOR) -> MonitorInfo {
    let mut info = MonitorInfo::default();
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if GetMonitorInfoW(hmon, &mut mi).as_bool() { (info.monitor, info.work) = (mi.rcMonitor, mi.rcWork); }
    let (mut dx, mut dy) = (96u32, 96u32);
    if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() && dx >= 96 { info.dpi = dx as f32; }
    info
}
pub fn monitor_from_point(pt: POINT) -> MonitorInfo { unsafe { query_hmon(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)) } }
pub fn monitor_from_rect(rect: RECT) -> MonitorInfo { unsafe { query_hmon(MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST)) } }
pub fn cursor_monitor() -> MonitorInfo { let mut pt = POINT::default(); unsafe { let _ = GetCursorPos(&mut pt); } monitor_from_point(pt) }

pub fn known_folder_path(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let pwstr = SHGetKnownFolderPath(id, Default::default(), None).ok()?;
        let res = pwstr.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(pwstr.0 as *const _));
        res
    }
}

pub fn system_uses_dark_theme() -> bool {
    unsafe {
        let (kw, vw) = (to_wide_null(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"), to_wide_null("AppsUseLightTheme"));
        let mut hkey = Default::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(kw.as_ptr()), 0, KEY_READ, &mut hkey).is_err() { return false; }
        let (mut val, mut bytes, mut kind) = (1u32, 4u32, REG_DWORD);
        let ok = RegQueryValueExW(hkey, PCWSTR(vw.as_ptr()), None, Some(&mut kind), Some(&mut val as *mut u32 as *mut u8), Some(&mut bytes)).is_ok();
        let _ = RegCloseKey(hkey);
        ok && val == 0
    }
}

pub fn apply_dwm_appearance(hwnd: HWND, rounded: bool, dark: bool) {
    unsafe {
        if rounded {
            let pref: u32 = 2; // DWMWCP_ROUND
            let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(33), &pref as *const u32 as *const _, 4);
        }
        let dark_val = i32::from(dark);
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(20), &dark_val as *const i32 as *const _, 4);
    }
}

pub fn apply_peek_protection(hwnd: HWND) {
    if hwnd.0.is_null() { return; }
    let one: u32 = 1;
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(12), &one as *const u32 as *const _, 4);
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(11), &one as *const u32 as *const _, 4);
    }
}

pub fn set_capture_excluded(hwnd: HWND, excluded: bool) {
    if hwnd.0.is_null() { return; }
    let aff = if excluded { WINDOW_DISPLAY_AFFINITY(0x11) } else { WDA_NONE };
    unsafe { let _ = SetWindowDisplayAffinity(hwnd, aff); }
}

#[repr(C)]
struct DqOpts { dw_size: u32, thread_type: i32, apartment_type: i32 }
#[link(name = "coremessaging")]
extern "system" {
    fn CreateDispatcherQueueController(options: DqOpts, controller: *mut *mut std::ffi::c_void) -> i32;
}
struct CompRt { _q: IUnknown, comp: Compositor }
thread_local! { static COMP_RT: RefCell<Option<Result<CompRt, ()>>> = const { RefCell::new(None) }; }

unsafe extern "system" fn glass_backer_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCHITTEST { return LRESULT(HTTRANSPARENT as isize); }
    DefWindowProcW(hwnd, msg, wp, lp)
}

fn with_comp<R>(f: impl FnOnce(&Compositor) -> Option<R>) -> Option<R> {
    COMP_RT.with(|cell| {
        let mut slot = cell.try_borrow_mut().ok()?;
        if slot.is_none() {
            let init = (|| -> Result<CompRt, ()> {
                unsafe {
                    let _ = RoInitialize(RO_INIT_SINGLETHREADED);
                    let mut raw_q: *mut std::ffi::c_void = std::ptr::null_mut();
                    let hr = CreateDispatcherQueueController(DqOpts { dw_size: std::mem::size_of::<DqOpts>() as u32, thread_type: 2, apartment_type: 2 }, &mut raw_q);
                    if hr < 0 || raw_q.is_null() { return Err(()); }
                    Ok(CompRt { _q: IUnknown::from_raw(raw_q), comp: Compositor::new().map_err(|_| ())? })
                }
            })();
            *slot = Some(init);
        }
        f(&slot.as_ref()?.as_ref().ok()?.comp)
    })
}

pub struct GlassBacker {
    pub hwnd: HWND, target: Option<DesktopWindowTarget>, _root: ContainerVisual,
    visual: SpriteVisual, geom: CompositionRoundedRectangleGeometry, _clip: CompositionGeometricClip,
    rect: [i32; 4], rad: i32, vis: bool, topmost: bool, dark: bool, excl: bool, failed: bool,
}
impl GlassBacker {
    pub fn new(topmost: bool, dark: bool, excl: bool) -> Option<Self> {
        let cls = w!("ClipLineGlassBackerClass");
        let hinst = register_class(cls, Some(glass_backer_proc), IDC_ARROW, Default::default(), false).ok()?;
        let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | if topmost { WS_EX_TOPMOST } else { Default::default() };
        let hwnd = unsafe { CreateWindowExW(ex, cls, w!(""), WS_POPUP, 0, 0, 1, 1, None, None, hinst, None).ok()? };
        let (one, dn) = (1u32, 1u32);
        unsafe {
            let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(17), &one as *const u32 as *const _, 4);
            let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(33), &dn as *const u32 as *const _, 4);
            let dv = u32::from(dark);
            let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(20), &dv as *const u32 as *const _, 4);
        }
        apply_peek_protection(hwnd);
        if excl { set_capture_excluded(hwnd, true); }
        let made = with_comp(|comp| {
            let interop: ICompositorDesktopInterop = comp.cast().ok()?;
            let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, false).ok()? };
            let (root, visual) = (comp.CreateContainerVisual().ok()?, comp.CreateSpriteVisual().ok()?);
            let (brush, geom) = (comp.CreateHostBackdropBrush().ok()?, comp.CreateRoundedRectangleGeometry().ok()?);
            let clip = comp.CreateGeometricClipWithGeometry(&geom).ok()?;
            visual.SetBrush(&brush).ok()?; visual.SetClip(&clip).ok()?;
            visual.SetSize(Vector2 { X: 1.0, Y: 1.0 }).ok()?; geom.SetSize(Vector2 { X: 1.0, Y: 1.0 }).ok()?;
            root.Children().ok()?.InsertAtTop(&visual).ok()?; target.SetRoot(&root).ok()?;
            Some((target, root, visual, geom, clip))
        });
        let Some((target, root, visual, geom, clip)) = made else { unsafe { let _ = DestroyWindow(hwnd); } return None; };
        Some(Self { hwnd, target: Some(target), _root: root, visual, geom, _clip: clip, rect: [0; 4], rad: -1, vis: false, topmost, dark, excl, failed: false })
    }
    pub fn hide(&mut self) { if self.vis && !self.hwnd.0.is_null() { self.vis = false; unsafe { let _ = ShowWindow(self.hwnd, windows::Win32::UI::WindowsAndMessaging::SW_HIDE); } } }
    #[allow(clippy::too_many_arguments)]
    pub fn sync_slot(slot: &mut Option<Self>, owner: HWND, enabled: bool, rect: [i32; 4], rad_px: f32, dark: bool, vis: bool, topmost: bool, excl: bool) {
        if !enabled { if let Some(b) = slot.as_mut() { b.hide(); } return; }
        if slot.is_none() && vis && rect[2] > 2 && rect[3] > 2 { *slot = Self::new(topmost, dark, excl); }
        if let Some(b) = slot.as_mut() { b.sync(owner, rect, rad_px, dark, vis, topmost, excl); }
    }
    #[allow(clippy::too_many_arguments)]
    pub fn sync(&mut self, owner: HWND, rect: [i32; 4], rad_px: f32, dark: bool, vis: bool, topmost: bool, excl: bool) {
        if self.failed || self.hwnd.0.is_null() || owner.0.is_null() { return; }
        if !vis || rect[2] <= 2 || rect[3] <= 2 || unsafe { !IsWindow(owner).as_bool() } { self.hide(); return; }
        if self.dark != dark { self.dark = dark; let dv = u32::from(dark); unsafe { let _ = DwmSetWindowAttribute(self.hwnd, DWMWINDOWATTRIBUTE(20), &dv as *const u32 as *const _, 4); } }
        if self.excl != excl { self.excl = excl; set_capture_excluded(self.hwnd, excl); }
        if self.topmost != topmost {
            self.topmost = topmost;
            let ex = unsafe { GetWindowLongPtrW(self.hwnd, windows::Win32::UI::WindowsAndMessaging::GWL_EXSTYLE) } as u32;
            let nx = if topmost { ex | WS_EX_TOPMOST.0 } else { ex & !WS_EX_TOPMOST.0 };
            unsafe {
                SetWindowLongPtrW(self.hwnd, windows::Win32::UI::WindowsAndMessaging::GWL_EXSTYLE, nx as isize);
                let _ = SetWindowPos(self.hwnd, if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
        let ri = rad_px.max(0.0).round() as i32;
        if self.rect[2] != rect[2] || self.rect[3] != rect[3] || self.rad != ri {
            let sz = Vector2 { X: rect[2] as f32, Y: rect[3] as f32 };
            let rr = (ri as f32).min(sz.X * 0.5).min(sz.Y * 0.5).max(0.0);
            if self.visual.SetSize(sz).is_err() || self.geom.SetSize(sz).is_err() || self.geom.SetCornerRadius(Vector2 { X: rr, Y: rr }).is_err() {
                self.failed = true; self.hide(); return;
            }
            self.rad = ri;
        }
        let z_ok = unsafe { GetWindow(owner, GW_HWNDNEXT).ok() == Some(self.hwnd) };
        if self.vis && z_ok && self.rect == rect { return; }
        let fl = if z_ok { SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW } else { SWP_NOACTIVATE | SWP_SHOWWINDOW };
        unsafe { let _ = SetWindowPos(self.hwnd, if z_ok { HWND::default() } else { owner }, rect[0], rect[1], rect[2], rect[3], fl); }
        (self.rect, self.vis) = (rect, true);
    }
}
impl Drop for GlassBacker {
    fn drop(&mut self) {
        if let Some(t) = self.target.take() { let _ = t.SetRoot(None); }
        if !self.hwnd.0.is_null() { unsafe { let _ = DestroyWindow(self.hwnd); } }
    }
}

pub fn create_ui_font(px_height: i32, semibold: bool, is_zh: bool) -> HFONT {
    let face_w = to_wide_null(if is_zh { "Microsoft YaHei UI" } else { "Segoe UI" });
    unsafe {
        CreateFontW(-px_height, 0, 0, 0, if semibold { FW_SEMIBOLD.0 } else { FW_NORMAL.0 } as i32, 0, 0, 0, DEFAULT_CHARSET.0 as u32, OUT_DEFAULT_PRECIS.0 as u32, CLIP_DEFAULT_PRECIS.0 as u32, CLEARTYPE_QUALITY.0 as u32, (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32, PCWSTR(face_w.as_ptr()))
    }
}

pub fn register_class(name: PCWSTR, proc: WNDPROC, cursor: PCWSTR, style: WNDCLASS_STYLES, with_icon: bool) -> windows::core::Result<HINSTANCE> {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let hicon = if with_icon {
            #[allow(clippy::manual_dangling_ptr)]
            const ICON_RES_ID: PCWSTR = PCWSTR(1usize as *const u16);
            LoadIconW(hinst, ICON_RES_ID).or_else(|_| LoadIconW(None, IDI_APPLICATION)).unwrap_or_default()
        } else { Default::default() };
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, style, lpfnWndProc: proc, hInstance: hinst,
            hIcon: hicon, hIconSm: hicon, hCursor: LoadCursorW(None, cursor).unwrap_or_default(), lpszClassName: name, ..Default::default()
        };
        RegisterClassExW(&wc);
        Ok(hinst)
    }
}

struct DibCanvas { mem_dc: HDC, dib: HBITMAP, old_bmp: HGDIOBJ, #[allow(dead_code)] bits: *mut u8 }
impl DibCanvas {
    unsafe fn create(w: i32, h: i32) -> windows::core::Result<Self> {
        let mem_dc = CreateCompatibleDC(None);
        if mem_dc.is_invalid() { return Err(windows::core::Error::from_win32()); }
        let bmi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).inspect_err(|_| { let _ = DeleteDC(mem_dc); })?;
        let old_bmp = SelectObject(mem_dc, HGDIOBJ(dib.0));
        Ok(Self { mem_dc, dib, old_bmp, bits: bits as *mut u8 })
    }
}
impl Drop for DibCanvas {
    fn drop(&mut self) {
        unsafe {
            if !self.mem_dc.is_invalid() && !self.old_bmp.is_invalid() { SelectObject(self.mem_dc, self.old_bmp); }
            if !self.dib.is_invalid() { let _ = DeleteObject(HGDIOBJ(self.dib.0)); }
            if !self.mem_dc.is_invalid() { let _ = DeleteDC(self.mem_dc); }
        }
    }
}

pub struct LayeredSurface {
    pub width_px: i32, pub height_px: i32, pub dpi: f32, canvas: DibCanvas,
    pub rt: ID2D1DCRenderTarget, pub layer: ID2D1Layer, pub solid: ID2D1SolidColorBrush,
}
impl LayeredSurface {
    pub fn ensure(slot: &mut Option<Self>, d2d: &ID2D1Factory, width_px: i32, height_px: i32, dpi: f32) -> windows::core::Result<bool> {
        let (w, h) = (width_px.max(1), height_px.max(1));
        if let Some(s) = slot {
            if s.width_px == w && s.height_px == h {
                if (s.dpi - dpi).abs() > 0.1 { unsafe { s.rt.SetDpi(dpi, dpi); } s.dpi = dpi; }
                return Ok(false);
            }
        }
        *slot = None;
        unsafe {
            let canvas = DibCanvas::create(w, h)?;
            let (rt, solid) = create_dc_rt(d2d, dpi)?;
            rt.BindDC(canvas.mem_dc, &RECT { left: 0, top: 0, right: w, bottom: h })?;
            rt.SetDpi(dpi, dpi);
            let layer = rt.CreateLayer(None)?;
            *slot = Some(Self { width_px: w, height_px: h, dpi, canvas, rt, layer, solid });
            Ok(true)
        }
    }

    pub fn present(&self, hwnd: HWND, dst_x: i32, dst_y: i32) {
        unsafe {
            let (dst, sz, src) = (POINT { x: dst_x, y: dst_y }, SIZE { cx: self.width_px, cy: self.height_px }, POINT::default());
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let _ = UpdateLayeredWindow(hwnd, None, Some(&dst), Some(&sz), self.canvas.mem_dc, Some(&src), COLORREF(0), Some(&blend), ULW_ALPHA);
        }
    }

    pub fn move_window(hwnd: HWND, dst_x: i32, dst_y: i32) {
        unsafe { let _ = SetWindowPos(hwnd, HWND_TOPMOST, dst_x, dst_y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE); }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlideMode { Idle, SlidingIn, SlidingOut }

#[derive(Debug, Clone)]
pub struct SlideAnim { pub offset_y: f32, pub mode: SlideMode, pub start: f32, pub target: f32, pub started: Instant, pub duration_secs: f32 }
impl SlideAnim {
    pub fn new(hidden_y: f32, duration_secs: f32) -> Self {
        Self { offset_y: hidden_y, mode: SlideMode::Idle, start: hidden_y, target: hidden_y, started: Instant::now(), duration_secs }
    }
    pub fn start_to(&mut self, mode: SlideMode, target: f32) {
        (self.mode, self.start, self.target, self.started) = (mode, self.offset_y, target, Instant::now());
    }
    pub fn tick(&mut self, now: Instant) -> Option<SlideMode> {
        if self.mode == SlideMode::Idle { return None; }
        let t = (now.saturating_duration_since(self.started).as_secs_f32() / self.duration_secs.max(0.01)).clamp(0.0, 1.0);
        self.offset_y = self.start + (self.target - self.start) * (1.0 - (1.0 - t).powi(3));
        if t >= 1.0 { let done = self.mode; self.mode = SlideMode::Idle; Some(done) } else { None }
    }
}

enum MenuNode<T> { Item { label: String, flags: MENU_ITEM_FLAGS, act: Option<T> }, Sep, Sub { label: String, child: Vec<MenuNode<T>> } }
pub struct MenuBuilder<T> { nodes: Vec<MenuNode<T>> }
impl<T> Default for MenuBuilder<T> { fn default() -> Self { Self { nodes: Vec::new() } } }
impl<T> MenuBuilder<T> {
    pub fn new() -> Self { Self::default() }
    fn push(mut self, label: impl Into<String>, flags: MENU_ITEM_FLAGS, act: Option<T>) -> Self {
        self.nodes.push(MenuNode::Item { label: label.into(), flags, act });
        self
    }
    pub fn item(self, label: impl Into<String>, act: T) -> Self { self.push(label, MF_STRING, Some(act)) }
    pub fn checked(self, label: impl Into<String>, on: bool, act: T) -> Self { self.push(label, MF_STRING | if on { MF_CHECKED } else { MF_UNCHECKED }, Some(act)) }
    pub fn enabled_if(self, label: impl Into<String>, en: bool, act: T) -> Self { self.push(label, MF_STRING | if en { Default::default() } else { MF_DISABLED | MF_GRAYED }, Some(act)) }
    pub fn disabled(self, label: impl Into<String>) -> Self { self.push(label, MF_STRING | MF_DISABLED | MF_GRAYED, None) }
    pub fn sep(mut self) -> Self { self.nodes.push(MenuNode::Sep); self }
    pub fn submenu(mut self, label: impl Into<String>, child: MenuBuilder<T>) -> Self { self.nodes.push(MenuNode::Sub { label: label.into(), child: child.nodes }); self }

    unsafe fn build_hmenu(nodes: Vec<MenuNode<T>>, actions: &mut Vec<Option<T>>) -> Option<HMENU> {
        let hmenu = CreatePopupMenu().ok()?;
        for node in nodes {
            match node {
                MenuNode::Sep => { let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null()); }
                MenuNode::Item { label, flags, act } => {
                    let id = if act.is_some() { actions.push(act); actions.len() } else { 0 };
                    let w = to_wide_null(&label);
                    let _ = AppendMenuW(hmenu, flags, id, PCWSTR(w.as_ptr()));
                }
                MenuNode::Sub { label, child } => if let Some(sub) = Self::build_hmenu(child, actions) {
                    let w = to_wide_null(&label);
                    if AppendMenuW(hmenu, MF_STRING | MF_POPUP, sub.0 as usize, PCWSTR(w.as_ptr())).is_err() { let _ = DestroyMenu(sub); }
                },
            }
        }
        Some(hmenu)
    }

    pub fn track(self, owner: HWND, pt: POINT) -> Option<T> {
        let mut actions = Vec::new();
        unsafe {
            let hmenu = Self::build_hmenu(self.nodes, &mut actions)?;
            let _ = SetForegroundWindow(owner);
            let chosen = TrackPopupMenuEx(hmenu, (TPM_LEFTALIGN | TPM_RETURNCMD | TPM_RIGHTBUTTON).0, pt.x, pt.y, owner, None);
            let _ = PostMessageW(owner, WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(hmenu);
            actions.into_iter().nth((chosen.0 as usize).checked_sub(1)?).flatten()
        }
    }
}

const ID_EDIT_NUM: i32 = 101;
const ID_COMBO_UNIT: i32 = 102;
const ID_STATIC_HINT: i32 = 103;
static DIALOG_OPEN: AtomicBool = AtomicBool::new(false);
struct DialogState { is_zh: bool, result_hours: Option<u32>, done: bool }

pub fn initial_custom_input(current_hours: u32) -> (u32, bool) {
    if current_hours == 0 { (48, false) }
    else if current_hours >= 72 && current_hours.is_multiple_of(24) { (current_hours / 24, true) }
    else { (current_hours.clamp(MIN_AUTO_CLEAR_HOURS, MAX_AUTO_CLEAR_HOURS), false) }
}

pub fn parse_custom_auto_clear_hours(raw: &str, is_days: bool) -> Result<u32, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() { return Err("empty"); }
    let val: u32 = trimmed.parse().map_err(|_| "invalid")?;
    if val < 1 { return Err("range"); }
    let total = if is_days { val.checked_mul(24).ok_or("range")? } else { val };
    if (MIN_AUTO_CLEAR_HOURS..=MAX_AUTO_CLEAR_HOURS).contains(&total) { Ok(total) } else { Err("range") }
}

unsafe extern "system" fn custom_dialog_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_CREATE { stash_create_userdata(hwnd, lparam); return LRESULT(0); }
    let Some(state_cell) = get_userdata::<RefCell<DialogState>>(hwnd) else { return DefWindowProcW(hwnd, msg, wparam, lparam); };
    match msg {
        WM_CTLCOLORSTATIC => {
            let hdc = HDC(wparam.0 as *mut _);
            if GetDlgItem(hwnd, ID_STATIC_HINT).ok() == Some(HWND(lparam.0 as *mut _)) { SetTextColor(hdc, COLORREF(0x0078_7068)); }
            SetBkMode(hdc, TRANSPARENT);
            LRESULT(GetSysColorBrush(COLOR_BTNFACE).0 as isize)
        }
        WM_COMMAND => {
            let (cmd_id, code) = ((wparam.0 & 0xFFFF) as i32, ((wparam.0 >> 16) & 0xFFFF) as u32);
            if code == BN_CLICKED || cmd_id == IDOK.0 || cmd_id == IDCANCEL.0 {
                if cmd_id == IDOK.0 {
                    let raw = GetDlgItem(hwnd, ID_EDIT_NUM).map(|h| read_window_text(h)).unwrap_or_default();
                    let is_days = GetDlgItem(hwnd, ID_COMBO_UNIT).is_ok_and(|h| SendMessageW(h, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 == 1);
                    match parse_custom_auto_clear_hours(&raw, is_days) {
                        Ok(hours) => {
                            if let Ok(mut s) = state_cell.try_borrow_mut() { (s.result_hours, s.done) = (Some(hours), true); }
                            let _ = DestroyWindow(hwnd);
                        }
                        Err(_) => {
                            let is_zh = state_cell.try_borrow().map(|s| s.is_zh).unwrap_or(true);
                            msg_box(Some(hwnd), t(is_zh, "输入有误", "Invalid Duration"),
                                t(is_zh, "请输入有效整数：\n• 小时范围：1 ~ 8760\n• 天数范围：1 ~ 365", "Please enter a whole number:\n• Hours: 1 to 8760\n• Days: 1 to 365"),
                                MB_OK | MB_ICONWARNING);
                            if let Ok(edit) = GetDlgItem(hwnd, ID_EDIT_NUM) {
                                let _ = SetFocus(edit);
                                let _ = SendMessageW(edit, EM_SETSEL, WPARAM(0), LPARAM(-1isize));
                            }
                        }
                    }
                    return LRESULT(0);
                } else if cmd_id == IDCANCEL.0 {
                    if let Ok(mut s) = state_cell.try_borrow_mut() { s.done = true; }
                    let _ = DestroyWindow(hwnd);
                    return LRESULT(0);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CLOSE => { if let Ok(mut s) = state_cell.try_borrow_mut() { s.done = true; } let _ = DestroyWindow(hwnd); LRESULT(0) }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn prompt_custom_auto_clear_hours(current_hours: u32, is_zh: bool) -> Option<u32> {
    if DIALOG_OPEN.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() { return None; }
    struct Guard;
    impl Drop for Guard { fn drop(&mut self) { DIALOG_OPEN.store(false, Ordering::Release); } }
    let _guard = Guard;

    let (initial_num, initial_is_days) = initial_custom_input(current_hours);
    unsafe {
        let cls = w!("ClipLineCustomClearDialogClass");
        let hinst = register_class(cls, Some(custom_dialog_wnd_proc), IDC_ARROW, Default::default(), true).ok()?;
        let mon = cursor_monitor();
        let dip = |v: f32| (v * mon.scale()).round() as i32;
        let (style, ex) = (WS_CAPTION | WS_SYSMENU | WS_POPUP, WS_EX_TOPMOST | WS_EX_DLGMODALFRAME);
        let mut wr = RECT { left: 0, top: 0, right: dip(344.0), bottom: dip(156.0) };
        if AdjustWindowRectExForDpi(&mut wr, style, false, ex, mon.dpi as u32).is_err() { let _ = AdjustWindowRectEx(&mut wr, style, false, ex); }
        let (ww, wh) = (wr.right - wr.left, wr.bottom - wr.top);
        let [px, py, ..] = mon.clamp_rect(mon.work.left + ((mon.work.right - mon.work.left) - ww) / 2, mon.work.top + ((mon.work.bottom - mon.work.top) - wh) / 2, ww, wh);
        let (main_f, hint_f) = (create_ui_font(dip(15.0), false, is_zh), create_ui_font(dip(12.5), false, is_zh));
        let state_cell = RefCell::new(DialogState { is_zh, result_hours: None, done: false });
        let title_w = to_wide_null(t(is_zh, "自定义自动清除时间", "Custom Auto-Clear Duration"));
        let Ok(hwnd) = CreateWindowExW(ex, cls, PCWSTR(title_w.as_ptr()), style, px, py, ww, wh, None, None, hinst, Some(&state_cell as *const _ as *const _)) else {
            let _ = (DeleteObject(HGDIOBJ(main_f.0)), DeleteObject(HGDIOBJ(hint_f.0)));
            return None;
        };

        let spawn = |c: PCWSTR, txt: &str, st: WINDOW_STYLE, cex: WINDOW_EX_STYLE, r: [f32; 4], id: i32, f: HFONT| {
            let tw = to_wide_null(txt);
            let h = CreateWindowExW(cex, c, PCWSTR(tw.as_ptr()), WS_CHILD | WS_VISIBLE | st, dip(r[0]), dip(r[1]), dip(r[2]), dip(r[3]), hwnd, HMENU(id as isize as *mut _), hinst, None).ok()?;
            let _ = SendMessageW(h, WM_SETFONT, WPARAM(f.0 as usize), LPARAM(0));
            Some(h)
        };
        let (num_str, vis) = (initial_num.to_string(), WINDOW_STYLE(0));
        spawn(w!("STATIC"), t(is_zh, "超过以下时长未使用的截图与文本将自动清除：", "Auto-clear unused shots & text after:"), vis, Default::default(), [18.0, 16.0, 308.0, 22.0], 100, main_f);
        if let Some(edit) = spawn(w!("EDIT"), &num_str, WS_TABSTOP | WINDOW_STYLE((ES_NUMBER | ES_AUTOHSCROLL) as u32), WS_EX_CLIENTEDGE, [18.0, 44.0, 196.0, 28.0], ID_EDIT_NUM, main_f) {
            let _ = SendMessageW(edit, EM_SETLIMITTEXT, WPARAM(5), LPARAM(0));
            let _ = SetFocus(edit);
            let _ = SendMessageW(edit, EM_SETSEL, WPARAM(0), LPARAM(-1isize));
        }
        if let Some(combo) = spawn(w!("COMBOBOX"), "", WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as u32), Default::default(), [224.0, 44.0, 102.0, 120.0], ID_COMBO_UNIT, main_f) {
            for lbl in [t(is_zh, "小时", "Hours"), t(is_zh, "天", "Days")] {
                let lw = to_wide_null(lbl);
                let _ = SendMessageW(combo, CB_ADDSTRING, WPARAM(0), LPARAM(lw.as_ptr() as isize));
            }
            let _ = SendMessageW(combo, CB_SETCURSEL, WPARAM(usize::from(initial_is_days)), LPARAM(0));
        }
        spawn(w!("STATIC"), t(is_zh, "范围：1 ~ 8760 小时（或 1 ~ 365 天）；复制使用会自动顺延", "Range: 1-8760 hours (1-365 days); copying resets timer"), vis, Default::default(), [18.0, 80.0, 308.0, 20.0], ID_STATIC_HINT, hint_f);
        spawn(w!("BUTTON"), t(is_zh, "确定", "OK"), WS_TABSTOP | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32), Default::default(), [158.0, 112.0, 80.0, 28.0], IDOK.0, main_f);
        spawn(w!("BUTTON"), t(is_zh, "取消", "Cancel"), WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32), Default::default(), [246.0, 112.0, 80.0, 28.0], IDCANCEL.0, main_f);

        show_fg(hwnd);
        let mut msg = MSG::default();
        while !state_cell.try_borrow().map(|s| s.done).unwrap_or(true) && GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_QUIT { PostQuitMessage(msg.wParam.0 as i32); break; }
            if !IsDialogMessageW(hwnd, &msg).as_bool() { let _ = TranslateMessage(&msg); DispatchMessageW(&msg); }
        }
        if !state_cell.try_borrow().map(|s| s.done).unwrap_or(true) { let _ = DestroyWindow(hwnd); }
        let _ = (DeleteObject(HGDIOBJ(main_f.0)), DeleteObject(HGDIOBJ(hint_f.0)));
        state_cell.into_inner().result_hours
    }
}

#[cfg(test)]
impl LayeredSurface {
    pub fn copy_pbgra(&self) -> (u32, u32, Vec<u8>) {
        let (w, h) = (self.width_px as u32, self.height_px as u32);
        let bytes = unsafe { std::slice::from_raw_parts(self.canvas.bits, (w * h * 4) as usize).to_vec() };
        (w, h, bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_duration_input_defaults_and_parsing() {
        assert_eq!(initial_custom_input(0), (48, false));
        assert_eq!(initial_custom_input(24), (24, false));
        assert_eq!(initial_custom_input(72), (3, true));
        assert_eq!(parse_custom_auto_clear_hours("1", false), Ok(1));
        assert_eq!(parse_custom_auto_clear_hours(" 48 ", false), Ok(48));
        assert_eq!(parse_custom_auto_clear_hours("3", true), Ok(72));
        assert_eq!(parse_custom_auto_clear_hours("365", true), Ok(8760));
        assert!(parse_custom_auto_clear_hours("", false).is_err());
        assert!(parse_custom_auto_clear_hours("0", false).is_err());
        assert!(parse_custom_auto_clear_hours("8761", false).is_err());
        assert!(parse_custom_auto_clear_hours("366", true).is_err());
    }
}
