use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use windows::core::{w, PCWSTR};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1DCRenderTarget, ID2D1SolidColorBrush, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, ScreenToClient, SetBkColor, SetTextColor,
    HBRUSH, HDC, HFONT, HGDIOBJ, PAINTSTRUCT,
};
use windows::Win32::UI::Controls::{
    EM_CHARFROMPOS, EM_GETLINE, EM_GETSEL, EM_LINEFROMCHAR, EM_LINEINDEX, EM_LINELENGTH,
    EM_POSFROMCHAR, EM_REPLACESEL, EM_SETLIMITTEXT, EM_SETMARGINS, EM_SETSEL,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_CONTROL, VK_ESCAPE, VK_MENU, VK_RETURN, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyWindow, GetForegroundWindow,
    GetWindowLongPtrW, IsChild, KillTimer, SendMessageW, SetLayeredWindowAttributes, SetTimer,
    SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, CS_DBLCLKS, EN_CHANGE,
    ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE, ES_NOHIDESEL, ES_WANTRETURN, GWLP_USERDATA,
    GWLP_WNDPROC, HMENU, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT,
    HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, LWA_ALPHA, MINMAXINFO,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SW_HIDE, SW_SHOWNA, SW_SHOWNOACTIVATE, WA_INACTIVE, WINDOW_STYLE, WM_ACTIVATE, WM_CHAR,
    WM_CLOSE, WM_COMMAND, WM_CTLCOLOREDIT, WM_DPICHANGED, WM_EXITSIZEMOVE, WM_GETMINMAXINFO,
    WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCALCSIZE,
    WM_NCDESTROY, WM_NCHITTEST, WM_PAINT, WM_SETFONT, WM_SIZE, WM_TIMER, WNDPROC, WS_CAPTION,
    WS_CHILD, WS_CLIPCHILDREN, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    WS_THICKFRAME, WS_VISIBLE, WS_VSCROLL,
};

use crate::app::{run_action, Action, AppCore};
use crate::draw::{col_rgba, draw_icon, pt2, DrawCtx, Icon};
use crate::i18n::t;
use crate::imaging::load_full_pbgra_from_file;
use crate::layout::{Pt, Rect};
use crate::model::{
    checklist_prefix_utf16_len, memo_palette, memo_todo_progress, normalize_crlf, normalize_lf,
    parse_memo_lines, toggle_or_add_todo_prefix, toggle_single_checklist_line, Rgba, ThumbBitmap,
    UiTheme,
};
use crate::state::CardFilter;
use crate::storage::{DesktopRect, PinnedShotRecord};
use crate::sys::normalize_path_key;
use crate::win::{
    apply_dwm_appearance, apply_peek_protection, client_rect, create_dc_rt, create_ui_font,
    cursor_monitor, get_userdata, invalidate, is_key_down, lparam_pt, monitor_from_point,
    monitor_from_rect, post_close, read_window_text, register_class, set_capture_excluded,
    show_fg, to_wide_null, track_mouse_leave, window_rect, GlassBacker,
};

const WM_MOUSELEAVE: u32 = 0x02A3;
const ID_TIMER_COPIED_FLASH: usize = 301;
const ID_TIMER_SAVE_DEBOUNCE: usize = 302;
const HEADER_H_DIP: f32 = 34.0;
const MIN_WIN_W_DIP: f32 = 268.0;
const MIN_WIN_H_DIP: f32 = 172.0;
const DEFAULT_MEMO_W_DIP: f32 = 296.0;
const DEFAULT_MEMO_H_DIP: f32 = 240.0;

#[inline] fn rgb_ref(c: Rgba) -> COLORREF { COLORREF((c.r as u32) | ((c.g as u32) << 8) | ((c.b as u32) << 16)) }
#[inline] fn dip_pt(lp: LPARAM, s: f32) -> Pt { let p = lparam_pt(lp); Pt::new(p.x as f32 / s, p.y as f32 / s) }
#[inline] unsafe fn send_msg(h: HWND, m: u32, w: usize, l: isize) -> isize { SendMessageW(h, m, WPARAM(w), LPARAM(l)).0 }
unsafe fn data_ref<'a>(hwnd: HWND) -> Option<&'a RefCell<FloatWinData>> { get_userdata(hwnd) }

#[derive(Default)]
pub struct FloatWinManager {
    pub memos: HashMap<String, HWND>, pub shots: HashMap<String, HWND>,
    pub popup_memo_id: Option<String>, pub quicklook_hwnd: Option<HWND>, pub search_hwnd: Option<HWND>,
}
impl FloatWinManager {
    pub fn has_popup_open(&self) -> bool { self.popup_memo_id.as_ref().is_some_and(|id| self.memos.contains_key(id)) || self.quicklook_hwnd.is_some() || self.search_hwnd.is_some() }
    pub fn any_focused(&self) -> bool { unsafe {
        let fg = GetForegroundWindow();
        !fg.0.is_null() && self.memos.values().chain(self.shots.values()).chain(self.quicklook_hwnd.iter()).chain(self.search_hwnd.iter()).any(|&h| h == fg || IsChild(h, fg).as_bool())
    } }
    pub fn take_all_hwnds(&mut self) -> Vec<HWND> {
        self.popup_memo_id = None;
        self.memos.drain().map(|(_, h)| h).chain(self.shots.drain().map(|(_, h)| h)).chain(self.quicklook_hwnd.take()).chain(self.search_hwnd.take()).collect()
    }
    pub fn collect_pinned_shots(&self) -> Vec<PinnedShotRecord> {
        self.shots.values().filter_map(|&hwnd| unsafe {
            let (d, wr) = (data_ref(hwnd)?.try_borrow().ok()?, window_rect(hwnd)?);
            let FloatMode::PinnedShot { ref img, .. } = d.mode else { return None };
            Some(PinnedShotRecord { path: img.path.to_string_lossy().to_string(), rect: DesktopRect { x: wr.left, y: wr.top, w: wr.right - wr.left, h: wr.bottom - wr.top }, topmost: d.topmost, opacity: d.opacity, dpi: Some(d.dpi as u32) })
        }).collect()
    }
}

struct ShotImg { path: PathBuf, bmp: ThumbBitmap, d2d: Option<ID2D1Bitmap> }
impl ShotImg {
    fn new(path: PathBuf, bmp: ThumbBitmap) -> Self { Self { path, bmp, d2d: None } }
    fn aspect_h(&self, w_px: i32) -> i32 { (w_px as f32 * (self.bmp.height as f32 / self.bmp.width.max(1) as f32)).round() as i32 }
    unsafe fn ensure_bmp(&mut self, rt: &ID2D1DCRenderTarget) -> Option<&ID2D1Bitmap> {
        if self.d2d.is_none() {
            let props = D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0 };
            self.d2d = rt.CreateBitmap(D2D_SIZE_U { width: self.bmp.width, height: self.bmp.height }, Some(self.bmp.bgra.as_ptr() as *const _), self.bmp.width * 4, &props).ok();
        }
        self.d2d.as_ref()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BtnId { Color, Todo, Copy, Pin, Topmost, Close, Ocr, Reset1x, Markup, SaveDesktop, Filter(usize) }

enum FloatMode {
    Memo { memo_id: String, color_idx: u8, pinned_desktop: bool, shaded: bool, restore_h_px: i32, todo_progress: (usize, usize) },
    PinnedShot { key: String, img: ShotImg },
    QuickLook { card_id: String, img: ShotImg },
    SearchBar { active_filter: CardFilter },
}

struct FloatWinData {
    core_ptr: *const RefCell<AppCore>, is_zh: bool, dark: bool, glass: bool, exclude_capture: bool, dpi: f32, topmost: bool, opacity: u8,
    backer: Option<GlassBacker>,
    edit_hwnd: HWND, edit_font: HFONT, bg_brush: HBRUSH,
    rt: Option<ID2D1DCRenderTarget>, solid: Option<ID2D1SolidColorBrush>,
    hovered_btn: Option<BtnId>, copied_flash: bool, suppress_change: bool, suppress_deactivate: bool, tracking_leave: bool,
    mode: FloatMode,
}

impl FloatWinData {
    #[allow(clippy::too_many_arguments)]
    fn new(core_cell: &RefCell<AppCore>, dpi: f32, is_zh: bool, dark: bool, glass: bool, exclude_capture: bool, topmost: bool, opacity: u8, mode: FloatMode) -> Self {
        Self { core_ptr: core_cell as *const _, is_zh, dark, glass, exclude_capture, dpi, topmost, opacity, backer: None, edit_hwnd: HWND::default(), edit_font: HFONT::default(), bg_brush: HBRUSH::default(), rt: None, solid: None, hovered_btn: None, copied_flash: false, suppress_change: false, suppress_deactivate: false, tracking_leave: false, mode }
    }
    fn wants_glass(&self) -> bool {
        self.glass && matches!(self.mode, FloatMode::QuickLook { .. } | FloatMode::SearchBar { .. })
    }
    unsafe fn sync_backer(&mut self, hwnd: HWND, visible: bool) {
        if !self.wants_glass() {
            if let Some(b) = self.backer.as_mut() { b.hide(); }
            return;
        }
        let Some(wr) = window_rect(hwnd) else { return };
        let rect = [wr.left, wr.top, wr.right - wr.left, wr.bottom - wr.top];
        let (rad, dark, topmost, excl) = (8.0 * self.scale(), self.dark, self.topmost, self.exclude_capture);
        GlassBacker::sync_slot(&mut self.backer, hwnd, true, rect, rad, dark, visible, topmost, excl);
    }
    fn scale(&self) -> f32 { (self.dpi / 96.0).max(1.0) }
    fn dip(&self, v: f32) -> i32 { (v * self.scale()).round() as i32 }
    fn bg_rgba(&self) -> Rgba { match &self.mode { FloatMode::Memo { color_idx, .. } => memo_palette(*color_idx, self.dark).bg_top, _ => UiTheme::for_dark(self.dark).capsule_bg } }
    fn text_rgba(&self) -> Rgba { match &self.mode { FloatMode::Memo { color_idx, .. } => memo_palette(*color_idx, self.dark).text, _ => UiTheme::for_dark(self.dark).capsule_text } }
    unsafe fn free_gdi(&mut self) {
        if !self.edit_font.0.is_null() { let _ = DeleteObject(HGDIOBJ(self.edit_font.0)); self.edit_font = HFONT::default(); }
        if !self.bg_brush.0.is_null() { let _ = DeleteObject(HGDIOBJ(self.bg_brush.0)); self.bg_brush = HBRUSH::default(); }
    }
    unsafe fn rebuild_gdi(&mut self) {
        self.free_gdi();
        (self.edit_font, self.bg_brush) = (create_ui_font(self.dip(14.5), false, self.is_zh), CreateSolidBrush(rgb_ref(self.bg_rgba())));
        if !self.edit_hwnd.0.is_null() { send_msg(self.edit_hwnd, WM_SETFONT, self.edit_font.0 as usize, 1); invalidate(self.edit_hwnd, true); }
    }
}
impl Drop for FloatWinData { fn drop(&mut self) { unsafe { self.free_gdi(); } } }

struct EditHookInfo { orig_proc: WNDPROC, parent_hwnd: HWND }
thread_local! { static EDIT_HOOKS: RefCell<HashMap<isize, EditHookInfo>> = RefCell::new(HashMap::new()); }

fn header_buttons(cw: f32, ch: f32, d: &FloatWinData) -> Vec<(BtnId, Rect)> {
    let mut out = Vec::new();
    let push_row = |out: &mut Vec<_>, mut x: f32, y: f32, h: f32, step: f32, list: &[(BtnId, f32)]| {
        for &(b, w) in list { out.push((b, Rect::from_xywh(x, y, w, h))); x += w + step; }
    };
    match &d.mode {
        FloatMode::Memo { pinned_desktop, .. } => {
            push_row(&mut out, 10.0, 6.0, 22.0, 4.0, &[(BtnId::Color, 22.0), (BtnId::Todo, 56.0)]);
            let mut rx = cw - 30.0;
            out.push((BtnId::Close, Rect::from_xywh(rx, 6.0, 22.0, 22.0)));
            rx -= 54.0;
            out.push((BtnId::Pin, Rect::from_xywh(rx, 6.0, 50.0, 22.0)));
            if *pinned_desktop { rx -= 42.0; out.push((BtnId::Topmost, Rect::from_xywh(rx, 6.0, 38.0, 22.0))); }
            out.push((BtnId::Copy, Rect::from_xywh(rx - 42.0, 6.0, 38.0, 22.0)));
        }
        FloatMode::PinnedShot { .. } => {
            let mut rx = cw - 8.0;
            for (b, w) in [(BtnId::Close, 22.0), (BtnId::Topmost, 38.0), (BtnId::Reset1x, 32.0), (BtnId::Ocr, 40.0), (BtnId::Copy, 38.0)] {
                out.push((b, Rect::from_xywh(rx - w, 6.0, w, 22.0))); rx -= w + 4.0;
            }
        }
        FloatMode::QuickLook { .. } => {
            push_row(&mut out, 12.0, ch - 34.0, 24.0, 6.0, &[(BtnId::Copy, 56.0), (BtnId::Ocr, 56.0), (BtnId::Pin, 64.0), (BtnId::Markup, 56.0), (BtnId::SaveDesktop, 68.0)]);
            out.push((BtnId::Close, Rect::from_xywh(cw - 32.0, 6.0, 22.0, 22.0)));
        }
        FloatMode::SearchBar { .. } => {
            for i in 0..5 { out.push((BtnId::Filter(i), Rect::from_xywh(12.0 + i as f32 * 58.0, 40.0, 52.0, 22.0))); }
            out.push((BtnId::Close, Rect::from_xywh(cw - 30.0, 8.0, 22.0, 22.0)));
        }
    }
    out
}

fn hit_btn(cw: f32, ch: f32, pt: Pt, d: &FloatWinData) -> Option<BtnId> { header_buttons(cw, ch, d).into_iter().find(|(_, r)| r.contains(pt)).map(|(b, _)| b) }

unsafe fn layout_edit(hwnd: HWND, d: &FloatWinData) {
    if d.edit_hwnd.0.is_null() { return; }
    let rc = client_rect(hwnd);
    match &d.mode {
        FloatMode::Memo { shaded, .. } => {
            let _ = ShowWindow(d.edit_hwnd, if *shaded { SW_HIDE } else { SW_SHOWNA });
            if *shaded { return; }
            let (hdr, bdr) = (d.dip(HEADER_H_DIP), d.dip(1.0).max(1));
            let _ = SetWindowPos(d.edit_hwnd, None, bdr, hdr, (rc.right - bdr * 2).max(40), (rc.bottom - hdr - d.dip(5.0)).max(24), SWP_NOZORDER | SWP_NOACTIVATE);
        }
        FloatMode::SearchBar { .. } => { let _ = SetWindowPos(d.edit_hwnd, None, d.dip(34.0), d.dip(8.0), (rc.right - d.dip(72.0)).max(120), d.dip(24.0), SWP_NOZORDER | SWP_NOACTIVATE); }
        _ => return,
    }
    let m = d.dip(8.0) as usize & 0xFFFF;
    send_msg(d.edit_hwnd, EM_SETMARGINS, 3, (m | (m << 16)) as isize);
}

unsafe fn read_edit_line(edit: HWND, li: isize) -> String {
    let cs = send_msg(edit, EM_LINEINDEX, li as usize, 0);
    let cl = send_msg(edit, EM_LINELENGTH, cs as usize, 0);
    if cl <= 0 { return String::new(); }
    let mut buf = vec![0u16; (cl as usize).max(4) + 2];
    buf[0] = (buf.len() - 1) as u16;
    let copied = send_msg(edit, EM_GETLINE, li as usize, buf.as_mut_ptr() as isize) as usize;
    String::from_utf16_lossy(&buf[..copied.min(buf.len())])
}

unsafe fn replace_edit_line(edit: HWND, li: isize, new_line: &str, caret_end: bool) {
    let s = send_msg(edit, EM_LINEINDEX, li as usize, 0);
    let len = send_msg(edit, EM_LINELENGTH, s as usize, 0);
    let wide = to_wide_null(new_line);
    send_msg(edit, EM_SETSEL, s as usize, s + len);
    send_msg(edit, EM_REPLACESEL, 1, wide.as_ptr() as isize);
    if caret_end { let pos = s as usize + new_line.encode_utf16().count(); send_msg(edit, EM_SETSEL, pos, pos as isize); }
}

unsafe fn edit_sel(edit: HWND) -> (u32, u32) {
    let (mut s, mut e) = (0u32, 0u32);
    send_msg(edit, EM_GETSEL, &mut s as *mut _ as usize, &mut e as *mut _ as isize);
    (s, e)
}

unsafe fn toggle_current_line_todo(edit: HWND) {
    let li = send_msg(edit, EM_LINEFROMCHAR, edit_sel(edit).0 as usize, 0);
    replace_edit_line(edit, li, &toggle_or_add_todo_prefix(&read_edit_line(edit, li)), true);
}

unsafe extern "system" fn edit_sub_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let Some((orig_proc, parent)) = EDIT_HOOKS.with(|m| m.try_borrow().ok().and_then(|map| map.get(&(hwnd.0 as isize)).map(|i| (i.orig_proc, i.parent_hwnd)))) else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    if msg == WM_NCDESTROY {
        let _ = EDIT_HOOKS.with(|m| m.try_borrow_mut().map(|mut map| map.remove(&(hwnd.0 as isize))));
        return CallWindowProcW(orig_proc, hwnd, msg, wparam, lparam);
    }
    let is_search = data_ref(parent).and_then(|c| c.try_borrow().ok()).is_some_and(|d| matches!(d.mode, FloatMode::SearchBar { .. }));
    match msg {
        WM_KEYDOWN => {
            let (vk, ctrl, shift) = (wparam.0 as u16, is_key_down(VK_CONTROL.0), is_key_down(VK_SHIFT.0));
            if ctrl && vk == b'A' as u16 { send_msg(hwnd, EM_SETSEL, 0, -1); return LRESULT(0); }
            if !is_search && ctrl && (vk == b'L' as u16 || vk == VK_RETURN.0) { toggle_current_line_todo(hwnd); return LRESULT(0); }
            if is_search && vk == VK_RETURN.0 {
                if let Some(d) = data_ref(parent).and_then(|c| c.try_borrow().ok()) { run_action(&*d.core_ptr, Action::CopyFirstSearchMatch); }
                post_close(parent); return LRESULT(0);
            }
            if !ctrl && !shift && vk == VK_ESCAPE.0 && data_ref(parent).and_then(|c| c.try_borrow().ok()).is_none_or(|d| !matches!(d.mode, FloatMode::Memo { pinned_desktop: true, .. })) {
                post_close(parent); return LRESULT(0);
            }
        }
        WM_CHAR if !is_search => {
            let (ch, ctrl) = (wparam.0 as u32, is_key_down(VK_CONTROL.0));
            if ch == 10 && ctrl { return LRESULT(0); }
            if ch == 13 && !ctrl {
                let (s, e) = edit_sel(hwnd);
                if s == e {
                    let li = send_msg(hwnd, EM_LINEFROMCHAR, s as usize, 0);
                    let ls = send_msg(hwnd, EM_LINEINDEX, li as usize, 0);
                    let lt = read_edit_line(hwnd, li);
                    if let Some((plen, _)) = checklist_prefix_utf16_len(&lt).filter(|(p, _)| (s as isize - ls).max(0) as usize >= *p) {
                        let u16s: Vec<u16> = lt.encode_utf16().collect();
                        if String::from_utf16_lossy(&u16s[plen.min(u16s.len())..]).trim().is_empty() { replace_edit_line(hwnd, li, "", true); }
                        else { let ins = to_wide_null("\r\n☐ "); send_msg(hwnd, EM_REPLACESEL, 1, ins.as_ptr() as isize); }
                        return LRESULT(0);
                    }
                }
            }
        }
        WM_LBUTTONDOWN if !is_search => {
            let ci = (send_msg(hwnd, EM_CHARFROMPOS, 0, lparam.0) as usize & 0xFFFF) as isize;
            let li = send_msg(hwnd, EM_LINEFROMCHAR, ci as usize, 0);
            let ls = send_msg(hwnd, EM_LINEINDEX, li as usize, 0);
            let lt = read_edit_line(hwnd, li);
            if let Some((plen, _)) = checklist_prefix_utf16_len(&lt) {
                let bx = (send_msg(hwnd, EM_POSFROMCHAR, ls as usize, 0) as i32 & 0xFFFF) as i16 as i32;
                if ((ci - ls).max(0) as usize) < plen && lparam_pt(lparam).x <= bx + 26 {
                    if let Some(updated) = toggle_single_checklist_line(&lt) {
                        replace_edit_line(hwnd, li, &updated, false);
                        send_msg(hwnd, EM_SETSEL, ci as usize, ci);
                        return LRESULT(0);
                    }
                }
            }
        }
        _ => {}
    }
    CallWindowProcW(orig_proc, hwnd, msg, wparam, lparam)
}

unsafe fn draw_pill(ctx: &DrawCtx<'_>, r: Rect, bg: Option<Rgba>, border: Option<Rgba>, fg: Rgba, lbl: &str) {
    if let Some(c) = bg { ctx.fill_rrect(r, 6.0, c); }
    if let Some(b) = border { ctx.stroke_rrect(r, 6.0, b, 0.85); }
    ctx.draw_text(lbl, &ctx.formats.btn, r, fg, false);
}

unsafe fn paint_float(hwnd: HWND, d: &mut FloatWinData) {
    let (mut ps, rc) = (PAINTSTRUCT::default(), client_rect(hwnd));
    let hdc: HDC = BeginPaint(hwnd, &mut ps);
    let Ok(core) = (&*d.core_ptr).try_borrow() else { let _ = EndPaint(hwnd, &ps); return; };
    let (d2d, dwrite, round_cap, formats, theme) = (&core.renderer.d2d_factory, &core.renderer.dwrite_factory, &core.renderer.round_cap_style, &core.renderer.formats, UiTheme::for_dark(d.dark));
    if d.rt.is_none() { if let Ok((rt, solid)) = create_dc_rt(d2d, d.dpi) { (d.rt, d.solid) = (Some(rt), Some(solid)); } }
    let (Some(rt), Some(solid)) = (d.rt.as_ref(), d.solid.as_ref()) else { let _ = EndPaint(hwnd, &ps); return; };
    if rt.BindDC(hdc, &rc).is_err() { let _ = EndPaint(hwnd, &ps); return; }
    rt.SetDpi(d.dpi, d.dpi);
    let (cw, ch) = (rc.right as f32 / d.scale(), rc.bottom as f32 / d.scale());
    let ctx = DrawCtx { d2d, dwrite, rt, solid, round_cap, formats, theme };
    let btns = header_buttons(cw, ch, d);
    let cop_lbl = if d.copied_flash { t(d.is_zh, "已复", "Done") } else { t(d.is_zh, "复制", "Copy") };
    let mut border_c = theme.capsule_border;
    let mut close_idle = theme.capsule_subtext;

    rt.BeginDraw();
    rt.SetTransform(&Matrix3x2::identity());
    match &mut d.mode {
        FloatMode::Memo { color_idx, pinned_desktop, shaded, todo_progress, .. } => {
            let p = memo_palette(*color_idx, d.dark);
            (border_c, close_idle) = (p.border, p.subtext);
            rt.Clear(Some(&col_rgba(p.bg_top)));
            ctx.fill_rrect(Rect::from_xywh(0.0, 0.0, cw, HEADER_H_DIP), 0.0, p.header);
            ctx.solid.SetColor(&col_rgba(p.border));
            rt.DrawLine(pt2(0.0, HEADER_H_DIP - 0.5), pt2(cw, HEADER_H_DIP - 0.5), ctx.solid, 1.0, None);
            if todo_progress.1 > 0 { ctx.draw_text(&format!("{}/{}", todo_progress.0, todo_progress.1), &formats.btn, Rect::from_xywh(94.0, 6.0, 38.0, 22.0), p.accent, false); }
            if *shaded { ctx.draw_text(t(d.is_zh, "双击展开", "Double-click"), &formats.btn, Rect::from_xywh(94.0, 6.0, 72.0, 22.0), p.subtext, false); }
            for &(btn, r) in &btns {
                let hov = d.hovered_btn == Some(btn);
                match btn {
                    BtnId::Color => { if hov { ctx.fill_rrect(r, 6.0, p.fold); } ctx.fill_ellipse(r.center_x(), r.center_y(), 6.0, 6.0, p.accent); ctx.stroke_ellipse(r.center_x(), r.center_y(), 6.0, 6.0, p.border, 1.0); }
                    BtnId::Todo => draw_pill(&ctx, r, Some(if hov { p.fold } else { p.bg_top }), Some(p.border), p.text, t(d.is_zh, "+ 待办", "+ Todo")),
                    BtnId::Copy => draw_pill(&ctx, r, (hov || d.copied_flash).then_some(if d.copied_flash { theme.copied_bg } else { p.fold }), None, if d.copied_flash { theme.copied_fg } else { p.text }, cop_lbl),
                    BtnId::Pin => draw_pill(&ctx, r, (hov || *pinned_desktop).then_some(if *pinned_desktop { p.accent } else { p.fold }), None, if *pinned_desktop { Rgba::rgb(255, 255, 255) } else { p.text }, if *pinned_desktop { t(d.is_zh, "收回", "Unpin") } else { t(d.is_zh, "贴桌面", "Pin") }),
                    BtnId::Topmost => draw_pill(&ctx, r, (hov || d.topmost).then_some(if d.topmost && !hov { p.bg_top } else { p.fold }), None, if d.topmost { p.accent } else { p.subtext }, t(d.is_zh, "置顶", "Top")),
                    _ => {}
                }
            }
        }
        FloatMode::PinnedShot { img, .. } => {
            rt.Clear(Some(&col_rgba(theme.capsule_bg)));
            if let Some(bmp) = img.ensure_bmp(rt) { rt.DrawBitmap(bmp, Some(&D2D_RECT_F { left: 0.0, top: HEADER_H_DIP, right: cw, bottom: ch }), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None); }
            ctx.fill_rrect(Rect::from_xywh(0.0, 0.0, cw, HEADER_H_DIP), 0.0, theme.capsule_bg);
            ctx.draw_text(&format!("{}×{}", img.bmp.width, img.bmp.height), &formats.btn_lead, Rect::from_xywh(10.0, 6.0, 90.0, 22.0), theme.capsule_subtext, false);
            for &(btn, r) in &btns {
                if btn == BtnId::Close { continue; }
                let hov = d.hovered_btn == Some(btn);
                let bg = (hov || (btn == BtnId::Topmost && d.topmost) || (btn == BtnId::Copy && d.copied_flash)).then_some(if btn == BtnId::Copy && d.copied_flash { theme.copied_bg } else { theme.capsule_accent_bg });
                let (lbl, fc) = match btn {
                    BtnId::Copy => (cop_lbl, if d.copied_flash { theme.copied_fg } else { theme.capsule_text }),
                    BtnId::Ocr => ("OCR", theme.capsule_text), BtnId::Reset1x => ("1:1", theme.capsule_text),
                    BtnId::Topmost => (t(d.is_zh, "置顶", "Top"), if d.topmost { theme.capsule_accent } else { theme.capsule_subtext }), _ => ("", theme.capsule_text),
                };
                draw_pill(&ctx, r, bg, None, fc, lbl);
            }
        }
        FloatMode::QuickLook { img, .. } => {
            rt.Clear(Some(&col_rgba(theme.capsule_bg)));
            let fname = img.path.file_name().and_then(|n| n.to_str()).unwrap_or("Screenshot");
            ctx.draw_text(&format!("{fname} · {}×{}", img.bmp.width, img.bmp.height), &formats.capsule, Rect::from_xywh(12.0, 6.0, cw - 52.0, 22.0), theme.capsule_text, false);
            let (bw_i, bh_i) = (img.bmp.width.max(1) as f32, img.bmp.height.max(1) as f32);
            if let Some(bmp) = img.ensure_bmp(rt) {
                let (bw, bh) = (cw - 24.0, (ch - 82.0).max(40.0));
                let sc = (bw / bw_i).min(bh / bh_i).min(1.0);
                let (dw, dh) = (bw_i * sc, bh_i * sc);
                let (dx, dy) = (12.0 + (bw - dw) * 0.5, 34.0 + (bh - dh) * 0.5);
                rt.DrawBitmap(bmp, Some(&D2D_RECT_F { left: dx, top: dy, right: dx + dw, bottom: dy + dh }), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
            for &(btn, r) in &btns {
                if btn == BtnId::Close { continue; }
                let hov = d.hovered_btn == Some(btn);
                let lbl = match btn { BtnId::Copy => t(d.is_zh, "复制", "Copy"), BtnId::Ocr => "OCR", BtnId::Pin => t(d.is_zh, "贴桌面", "Pin"), BtnId::Markup => t(d.is_zh, "标注", "Edit"), BtnId::SaveDesktop => t(d.is_zh, "存桌面", "Desktop"), _ => "" };
                draw_pill(&ctx, r, Some(if hov { theme.capsule_accent_bg } else { theme.capsule_bg_hover }), Some(theme.capsule_border), if hov { theme.capsule_accent } else { theme.capsule_text }, lbl);
            }
        }
        FloatMode::SearchBar { active_filter } => {
            rt.Clear(Some(&col_rgba(theme.capsule_bg)));
            draw_icon(&ctx, Icon::Search, 20.0, 20.0, 12.0, theme.capsule_accent);
            let names = if d.is_zh { ["全部", "便签", "截图", "剪贴", "链接"] } else { ["All", "Note", "Shot", "Clip", "Link"] };
            let filters = [CardFilter::All, CardFilter::Memo, CardFilter::Shot, CardFilter::Clip, CardFilter::Link];
            for &(btn, r) in &btns {
                if let BtnId::Filter(i) = btn {
                    let (act, hov) = (*active_filter == filters[i], d.hovered_btn == Some(btn));
                    draw_pill(&ctx, r, Some(if act { theme.capsule_accent } else if hov { theme.capsule_accent_bg } else { theme.capsule_bg_hover }), Some(theme.capsule_border), if act { Rgba::rgb(255, 255, 255) } else { theme.capsule_text }, names[i]);
                }
            }
        }
    }
    if let Some(&(_, cr)) = btns.iter().find(|&&(b, _)| b == BtnId::Close) {
        let hov = d.hovered_btn == Some(BtnId::Close);
        if hov { ctx.fill_rrect(cr, 6.0, Rgba::new(220, 60, 60, 40)); }
        draw_icon(&ctx, Icon::Close, cr.center_x(), cr.center_y(), 8.5, if hov { Rgba::rgb(210, 45, 45) } else { close_idle });
    }
    ctx.stroke_rrect(Rect::from_xywh(0.5, 0.5, cw - 1.0, ch - 1.0), 0.0, border_c, 1.0);
    let _ = rt.EndDraw(None, None);
    let _ = EndPaint(hwnd, &ps);
}

unsafe fn sync_memo_from_edit(d: &mut FloatWinData, flush_disk: bool) -> String {
    let lf = normalize_lf(&read_window_text(d.edit_hwnd));
    if let FloatMode::Memo { memo_id, todo_progress, .. } = &mut d.mode {
        *todo_progress = memo_todo_progress(&parse_memo_lines(&lf));
        if let Ok(mut core) = (&*d.core_ptr).try_borrow_mut() {
            if core.state.update_memo_content(memo_id, lf.clone()) {
                if flush_disk { core.save_notes(); }
                if core.panel.is_revealed { crate::panel::render_and_present(&mut core); }
            }
        }
    }
    lf
}

unsafe fn apply_topmost(hwnd: HWND, d: &mut FloatWinData, topmost: bool, show_win: bool) {
    (d.topmost, d.suppress_deactivate) = (topmost, true);
    let _ = SetWindowPos(hwnd, if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | if show_win { SWP_SHOWWINDOW } else { SWP_NOACTIVATE });
    d.suppress_deactivate = false;
    invalidate(hwnd, false);
}

unsafe fn handle_float_click(hwnd: HWND, cell: &RefCell<FloatWinData>, lparam: LPARAM) {
    let (mut post, mut focus_edit, mut core_ptr_opt) = (None, None, None);
    if let Ok(mut d) = cell.try_borrow_mut() {
        core_ptr_opt = Some(d.core_ptr);
        let (rc, s) = (client_rect(hwnd), d.scale());
        let Some(btn) = hit_btn(rc.right as f32 / s, rc.bottom as f32 / s, dip_pt(lparam, s), &d) else { return };
        let (hdr_px, dpi_u, tm, edit_h) = (d.dip(HEADER_H_DIP), d.dpi as u32, d.topmost, d.edit_hwnd);
        let (mut do_rebuild, mut do_sync, mut flash_copied, mut next_tm) = (false, false, false, None);
        match (&mut d.mode, btn) {
            (FloatMode::Memo { memo_id, color_idx, .. }, BtnId::Color) => { *color_idx = (*color_idx + 1) % 4; (do_rebuild, focus_edit) = (true, Some(edit_h)); post = Some(Action::SetMemoColor { memo_id: memo_id.clone(), color_idx: *color_idx }); }
            (FloatMode::Memo { .. }, BtnId::Todo) => { toggle_current_line_todo(edit_h); focus_edit = Some(edit_h); }
            (FloatMode::Memo { memo_id, .. }, BtnId::Copy) => { (do_sync, flash_copied, focus_edit) = (true, true, Some(edit_h)); post = Some(Action::CopyMemo(memo_id.clone())); }
            (FloatMode::Memo { memo_id, pinned_desktop, .. }, BtnId::Pin) => {
                *pinned_desktop = !*pinned_desktop;
                let rect = (*pinned_desktop).then(|| window_rect(hwnd).map(|wr| (DesktopRect { x: wr.left, y: wr.top, w: wr.right - wr.left, h: wr.bottom - wr.top }, dpi_u))).flatten();
                if *pinned_desktop { (next_tm, focus_edit) = (Some((tm, true)), Some(edit_h)); } else { do_sync = true; post_close(hwnd); }
                post = Some(Action::SetMemoDesktopPin { memo_id: memo_id.clone(), pinned: *pinned_desktop, rect });
            }
            (FloatMode::Memo { memo_id, .. }, BtnId::Topmost) => { (next_tm, focus_edit) = (Some((!tm, false)), Some(edit_h)); post = Some(Action::SetMemoTopmost { memo_id: memo_id.clone(), topmost: !tm }); }
            (FloatMode::Memo { memo_id, pinned_desktop, .. }, BtnId::Close) => {
                if *pinned_desktop { *pinned_desktop = false; do_sync = true; post = Some(Action::SetMemoDesktopPin { memo_id: memo_id.clone(), pinned: false, rect: None }); }
                post_close(hwnd);
            }
            (FloatMode::PinnedShot { img, .. }, BtnId::Copy) => { flash_copied = true; post = Some(Action::CopyShotByPath(img.path.clone())); }
            (FloatMode::PinnedShot { img, .. }, BtnId::Ocr) => post = Some(Action::OcrShot { card_id: String::new(), path: img.path.clone() }),
            (FloatMode::PinnedShot { img, .. }, BtnId::Reset1x) => {
                let nw = (img.bmp.width as i32).clamp(160, 1400);
                let _ = SetWindowPos(hwnd, None, 0, 0, nw, hdr_px + img.aspect_h(nw), SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
            }
            (FloatMode::PinnedShot { .. }, BtnId::Topmost) => next_tm = Some((!tm, false)),
            (FloatMode::PinnedShot { .. } | FloatMode::QuickLook { .. } | FloatMode::SearchBar { .. }, BtnId::Close) => post_close(hwnd),
            (FloatMode::QuickLook { card_id, .. }, BtnId::Copy) => post = Some(Action::CopyShot(card_id.clone())),
            (FloatMode::QuickLook { card_id, img }, BtnId::Ocr) => post = Some(Action::OcrShot { card_id: card_id.clone(), path: img.path.clone() }),
            (FloatMode::QuickLook { card_id, .. }, BtnId::Pin) => post = Some(Action::TogglePinShot(card_id.clone())),
            (FloatMode::QuickLook { card_id, .. }, BtnId::Markup) => { post = Some(Action::MarkupCard(card_id.clone())); post_close(hwnd); }
            (FloatMode::QuickLook { card_id, .. }, BtnId::SaveDesktop) => { post = Some(Action::SaveShotToDesktop(card_id.clone())); post_close(hwnd); }
            (FloatMode::SearchBar { active_filter }, BtnId::Filter(i)) => {
                let f = [CardFilter::All, CardFilter::Memo, CardFilter::Shot, CardFilter::Clip, CardFilter::Link][i];
                *active_filter = f; invalidate(hwnd, false); post = Some(Action::SetFilter(f)); focus_edit = Some(edit_h);
            }
            _ => {}
        }
        if do_sync { sync_memo_from_edit(&mut d, true); }
        if do_rebuild { d.rebuild_gdi(); invalidate(hwnd, true); }
        if let Some((tmost, show)) = next_tm { apply_topmost(hwnd, &mut d, tmost, show); }
        if flash_copied { d.copied_flash = true; SetTimer(hwnd, ID_TIMER_COPIED_FLASH, 1100, None); invalidate(hwnd, false); }
    }
    if let (Some(cp), Some(act)) = (core_ptr_opt, post) { run_action(&*cp, act); }
    if let Some(eh) = focus_edit.filter(|e| !e.0.is_null()) { let _ = SetFocus(eh); }
}

unsafe fn resize_edge_hit(pt: POINT, rc: RECT, b: i32) -> Option<u32> {
    match (pt.x < b, pt.x >= rc.right - b, pt.y < b, pt.y >= rc.bottom - b) {
        (true, _, true, _) => Some(HTTOPLEFT), (_, true, true, _) => Some(HTTOPRIGHT),
        (true, _, _, true) => Some(HTBOTTOMLEFT), (_, true, _, true) => Some(HTBOTTOMRIGHT),
        (true, ..) => Some(HTLEFT), (_, true, ..) => Some(HTRIGHT),
        (_, _, true, _) => Some(HTTOP), (_, _, _, true) => Some(HTBOTTOM), _ => None,
    }
}

unsafe fn close_all_opt(h: Option<HWND>) { if let Some(w) = h { post_close(w); } }

unsafe extern "system" fn float_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<FloatWinData>;
    if ptr.is_null() { return DefWindowProcW(hwnd, msg, wparam, lparam); }
    let cell = Rc::from_raw(ptr);
    let cell_keep = cell.clone();
    std::mem::forget(cell);

    match msg {
        WM_NCCALCSIZE => if wparam.0 != 0 { LRESULT(0) } else { DefWindowProcW(hwnd, msg, wparam, lparam) },
        WM_GETMINMAXINFO => {
            if let Ok(d) = cell_keep.try_borrow() {
                let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
                match d.mode {
                    FloatMode::Memo { shaded, .. } => { mmi.ptMinTrackSize.x = d.dip(MIN_WIN_W_DIP); mmi.ptMinTrackSize.y = d.dip(if shaded { HEADER_H_DIP } else { MIN_WIN_H_DIP }); }
                    FloatMode::PinnedShot { .. } => { mmi.ptMinTrackSize.x = d.dip(160.0); mmi.ptMinTrackSize.y = d.dip(120.0); }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let mut pt = lparam_pt(lparam);
            let _ = ScreenToClient(hwnd, &mut pt);
            let rc = client_rect(hwnd);
            let Ok(d) = cell_keep.try_borrow() else { return LRESULT(HTCLIENT as isize) };
            let s = d.scale();
            if matches!(d.mode, FloatMode::Memo { shaded: false, .. } | FloatMode::PinnedShot { .. }) {
                if let Some(ht) = resize_edge_hit(pt, rc, d.dip(6.0)) { return LRESULT(ht as isize); }
            }
            if hit_btn(rc.right as f32 / s, rc.bottom as f32 / s, Pt::new(pt.x as f32 / s, pt.y as f32 / s), &d).is_some() { return LRESULT(HTCLIENT as isize); }
            let cap = matches!(d.mode, FloatMode::PinnedShot { .. }) || (matches!(d.mode, FloatMode::Memo { .. }) && pt.y < d.dip(HEADER_H_DIP));
            LRESULT(if cap { HTCAPTION } else { HTCLIENT } as isize)
        }
        WM_SIZE => { if let Ok(mut d) = cell_keep.try_borrow_mut() { layout_edit(hwnd, &d); d.sync_backer(hwnd, true); } invalidate(hwnd, false); LRESULT(0) }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as u32 as f32;
            if new_dpi >= 96.0 { if let Ok(mut d) = cell_keep.try_borrow_mut() { d.dpi = new_dpi; d.rebuild_gdi(); } }
            let sug = &*(lparam.0 as *const RECT);
            let _ = SetWindowPos(hwnd, None, sug.left, sug.top, sug.right - sug.left, sug.bottom - sug.top, SWP_NOZORDER | SWP_NOACTIVATE);
            if let Ok(d) = cell_keep.try_borrow() { layout_edit(hwnd, &d); }
            invalidate(hwnd, true); LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            if let Ok(d) = cell_keep.try_borrow() {
                SetTextColor(HDC(wparam.0 as *mut _), rgb_ref(d.text_rgba()));
                SetBkColor(HDC(wparam.0 as *mut _), rgb_ref(d.bg_rgba()));
                return LRESULT(d.bg_brush.0 as isize);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_PAINT => { if let Ok(mut d) = cell_keep.try_borrow_mut() { paint_float(hwnd, &mut d); } LRESULT(0) }
        WM_MOUSEMOVE => {
            if let Ok(mut d) = cell_keep.try_borrow_mut() {
                if !d.tracking_leave { track_mouse_leave(hwnd); d.tracking_leave = true; }
                let (rc, s) = (client_rect(hwnd), d.scale());
                let hit = hit_btn(rc.right as f32 / s, rc.bottom as f32 / s, dip_pt(lparam, s), &d);
                if hit != d.hovered_btn { d.hovered_btn = hit; invalidate(hwnd, false); }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut d) = cell_keep.try_borrow_mut() { d.tracking_leave = false; if d.hovered_btn.take().is_some() { invalidate(hwnd, false); } }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            if let Ok(mut d) = cell_keep.try_borrow_mut() {
                if is_key_down(VK_CONTROL.0) || (matches!(d.mode, FloatMode::PinnedShot { .. }) && is_key_down(VK_MENU.0)) {
                    d.opacity = (d.opacity as i16 + if delta > 0 { 16 } else { -16 }).clamp(90, 255) as u8;
                    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), d.opacity, LWA_ALPHA);
                    let (op, cp) = (d.opacity, d.core_ptr);
                    if let FloatMode::Memo { ref memo_id, .. } = d.mode { if let Ok(mut c) = (&*cp).try_borrow_mut() { c.state.set_memo_opacity(memo_id, op); c.save_notes(); } }
                } else if let (hdr_px, FloatMode::PinnedShot { ref img, .. }) = (d.dip(HEADER_H_DIP), &d.mode) {
                    if let Some(wr) = window_rect(hwnd) {
                        let nw = ((wr.right - wr.left) as f32 * if delta > 0 { 1.08 } else { 0.925 }).clamp(160.0, 1600.0) as i32;
                        let _ = SetWindowPos(hwnd, None, 0, 0, nw, hdr_px + img.aspect_h(nw), SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let (mut relayout, mut flash, mut core_toggle, mut copy_path) = (false, false, None, None);
            if let (Some(wr), Ok(mut d)) = (window_rect(hwnd), cell_keep.try_borrow_mut()) {
                let (y_dip, hdr_px, def_px, min_px, cp) = (lparam_pt(lparam).y as f32 / d.scale(), d.dip(HEADER_H_DIP), d.dip(DEFAULT_MEMO_H_DIP), d.dip(MIN_WIN_H_DIP), d.core_ptr);
                match &mut d.mode {
                    FloatMode::Memo { memo_id, shaded, restore_h_px, .. } if y_dip < HEADER_H_DIP => {
                        if !*shaded { *restore_h_px = (wr.bottom - wr.top).max(def_px); }
                        *shaded = !*shaded;
                        let _ = SetWindowPos(hwnd, None, 0, 0, wr.right - wr.left, if *shaded { hdr_px } else { (*restore_h_px).max(min_px) }, SWP_NOMOVE | SWP_NOZORDER);
                        relayout = true; core_toggle = Some((cp, memo_id.clone(), *shaded));
                    }
                    FloatMode::PinnedShot { img, .. } if y_dip >= HEADER_H_DIP => { flash = true; copy_path = Some((cp, img.path.clone())); }
                    _ => {}
                }
                if relayout { layout_edit(hwnd, &d); invalidate(hwnd, true); }
                if flash { d.copied_flash = true; SetTimer(hwnd, ID_TIMER_COPIED_FLASH, 1100, None); invalidate(hwnd, false); }
            }
            if let Some((cp, mid, sh)) = core_toggle { if let Ok(mut c) = (&*cp).try_borrow_mut() { c.state.set_memo_shaded(&mid, sh); c.save_notes(); } }
            if let Some((cp, path)) = copy_path { run_action(&*cp, Action::CopyShotByPath(path)); }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => { handle_float_click(hwnd, &cell_keep, lparam); LRESULT(0) }
        WM_COMMAND if ((wparam.0 >> 16) & 0xFFFF) as u32 == EN_CHANGE => {
            let search_upd = cell_keep.try_borrow_mut().ok().and_then(|mut d| {
                if d.suppress_change { return None; }
                match d.mode {
                    FloatMode::Memo { .. } => { sync_memo_from_edit(&mut d, false); SetTimer(hwnd, ID_TIMER_SAVE_DEBOUNCE, 350, None); None }
                    FloatMode::SearchBar { .. } => Some((d.core_ptr, read_window_text(d.edit_hwnd))),
                    _ => None,
                }
            });
            if let Some((cp, q)) = search_upd { run_action(&*cp, Action::SetSearchQuery(q)); }
            LRESULT(0)
        }
        WM_TIMER => {
            if let Ok(mut d) = cell_keep.try_borrow_mut() {
                if wparam.0 == ID_TIMER_COPIED_FLASH { let _ = KillTimer(hwnd, ID_TIMER_COPIED_FLASH); d.copied_flash = false; invalidate(hwnd, false); }
                else if wparam.0 == ID_TIMER_SAVE_DEBOUNCE { let _ = KillTimer(hwnd, ID_TIMER_SAVE_DEBOUNCE); sync_memo_from_edit(&mut d, true); }
            }
            LRESULT(0)
        }
        WM_EXITSIZEMOVE => {
            let save_rect = cell_keep.try_borrow_mut().ok().and_then(|mut d| {
                d.sync_backer(hwnd, true);
                match &d.mode {
                    FloatMode::Memo { memo_id, pinned_desktop: true, .. } => window_rect(hwnd).map(|wr| (d.core_ptr, Action::SetMemoDesktopRect { memo_id: memo_id.clone(), rect: DesktopRect { x: wr.left, y: wr.top, w: wr.right - wr.left, h: wr.bottom - wr.top }, dpi: d.dpi as u32 })),
                    FloatMode::PinnedShot { .. } => Some((d.core_ptr, Action::SavePinnedShotsState)),
                    _ => None,
                }
            });
            if let Some((cp, act)) = save_rect { run_action(&*cp, act); }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let active = (wparam.0 & 0xFFFF) as u32;
            let (mut close_it, mut focus_clear) = (false, None);
            if let Ok(d) = cell_keep.try_borrow() {
                if active == WA_INACTIVE && !d.suppress_deactivate {
                    close_it = match d.mode { FloatMode::Memo { pinned_desktop, .. } => !pinned_desktop, FloatMode::QuickLook { .. } | FloatMode::SearchBar { .. } => true, FloatMode::PinnedShot { .. } => false };
                } else if active != WA_INACTIVE { focus_clear = Some(d.core_ptr); }
            }
            if close_it { post_close(hwnd); } else if let Some(cp) = focus_clear { run_action(&*cp, Action::ClearSelectionsAndSyncHotkeys); }
            LRESULT(0)
        }
        WM_CLOSE => {
            enum CloseKind { Memo { id: String, rm_empty: bool }, Shot(String), QuickLook, Search }
            let _ = KillTimer(hwnd, ID_TIMER_SAVE_DEBOUNCE);
            if let Ok(mut d) = cell_keep.try_borrow_mut() {
                d.backer = None;
                let cp = d.core_ptr;
                let kind = match &d.mode {
                    FloatMode::Memo { .. } => {
                        let empty = sync_memo_from_edit(&mut d, true).trim().is_empty();
                        let FloatMode::Memo { memo_id, pinned_desktop, .. } = &d.mode else { unreachable!() };
                        CloseKind::Memo { id: memo_id.clone(), rm_empty: !*pinned_desktop && empty }
                    }
                    FloatMode::PinnedShot { key, .. } => CloseKind::Shot(key.clone()),
                    FloatMode::QuickLook { .. } => CloseKind::QuickLook,
                    FloatMode::SearchBar { .. } => CloseKind::Search,
                };
                if let Ok(mut core) = (&*cp).try_borrow_mut() {
                    match kind {
                        CloseKind::Memo { id, rm_empty } => {
                            if rm_empty && core.state.remove_memo_immediately(&id) { core.save_notes(); }
                            core.memo_wins.memos.remove(&id);
                            if core.memo_wins.popup_memo_id.as_deref() == Some(id.as_str()) { core.memo_wins.popup_memo_id = None; }
                            core.refresh_panel(true); crate::panel::sync_selection_hotkeys(&mut core);
                        }
                        CloseKind::Shot(k) => {
                            core.memo_wins.shots.remove(&k);
                            for sd in core.state.screenshots.iter_mut().filter_map(|s| s.as_shot_mut()) { if normalize_path_key(&sd.path) == k { sd.pinned_desktop = false; } }
                            core.save_state(); core.refresh_panel(false);
                        }
                        CloseKind::QuickLook => core.memo_wins.quicklook_hwnd = None,
                        CloseKind::Search => core.memo_wins.search_hwnd = None,
                    }
                }
            }
            let _ = DestroyWindow(hwnd); LRESULT(0)
        }
        WM_NCDESTROY => { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0); drop(Rc::from_raw(ptr)); DefWindowProcW(hwnd, msg, wparam, lparam) }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn create_float_window(core_cell: &RefCell<AppCore>, rect: [i32; 4], topmost: bool, opacity: u8, dark: bool, mut data: FloatWinData) -> Option<HWND> {
    let cls = w!("ClipLineFloatWinClass");
    let hinst = register_class(cls, Some(float_wnd_proc), IDC_ARROW, CS_DBLCLKS, true).ok()?;
    let ex = WS_EX_TOOLWINDOW | WS_EX_LAYERED | if topmost { WS_EX_TOPMOST } else { Default::default() };
    let hwnd = CreateWindowExW(ex, cls, w!("ClipLine"), WS_POPUP | WS_THICKFRAME | WS_CAPTION | WS_CLIPCHILDREN, rect[0], rect[1], rect[2], rect[3], None, None, hinst, None).ok()?;
    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), opacity, LWA_ALPHA);
    apply_dwm_appearance(hwnd, true, dark);
    apply_peek_protection(hwnd);
    set_capture_excluded(hwnd, data.exclude_capture);
    data.rebuild_gdi();

    let edit_multi = match &data.mode { FloatMode::Memo { .. } => Some(true), FloatMode::SearchBar { .. } => Some(false), _ => None };
    if let Some(multi) = edit_multi {
        let style = WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_NOHIDESEL as u32) | if multi { WS_VSCROLL | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32) } else { WINDOW_STYLE(ES_AUTOHSCROLL as u32) };
        let init_txt = match &data.mode {
            FloatMode::Memo { memo_id, .. } => core_cell.try_borrow().ok().and_then(|c| c.state.memos.iter().find(|m| m.id == *memo_id).and_then(|m| m.as_memo().map(|md| normalize_crlf(&md.content)))).unwrap_or_default(),
            FloatMode::SearchBar { .. } => core_cell.try_borrow().ok().map(|c| c.state.search_query.clone()).unwrap_or_default(),
            _ => String::new(),
        };
        let winit = to_wide_null(&init_txt);
        if let Ok(eh) = CreateWindowExW(Default::default(), w!("EDIT"), PCWSTR(winit.as_ptr()), style, 0, 0, 100, 100, hwnd, HMENU(201isize as *mut _), hinst, None) {
            data.edit_hwnd = eh;
            send_msg(eh, WM_SETFONT, data.edit_font.0 as usize, 0);
            if multi { send_msg(eh, EM_SETLIMITTEXT, 0, 0); }
            let orig_raw = SetWindowLongPtrW(eh, GWLP_WNDPROC, edit_sub_proc as *const () as isize);
            let orig_proc = (orig_raw != 0).then(|| std::mem::transmute::<isize, unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>(orig_raw));
            let _ = EDIT_HOOKS.with(|m| m.try_borrow_mut().map(|mut map| map.insert(eh.0 as isize, EditHookInfo { orig_proc, parent_hwnd: hwnd })));
        }
    }
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(Rc::new(RefCell::new(data))) as isize);
    let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE);
    if let Some(Ok(d)) = data_ref(hwnd).map(|c| c.try_borrow()) { layout_edit(hwnd, &d); }
    Some(hwnd)
}

unsafe fn show_and_focus_edit(hwnd: HWND, caret_end: Option<usize>) {
    show_fg(hwnd);
    if let Some(Ok(mut d)) = data_ref(hwnd).map(|c| c.try_borrow_mut()) {
        d.sync_backer(hwnd, true);
        if !d.edit_hwnd.0.is_null() {
            let _ = SetFocus(d.edit_hwnd);
            let (s, e) = caret_end.map_or((0, -1isize), |end| (end, end as isize));
            send_msg(d.edit_hwnd, EM_SETSEL, s, e);
        }
    }
}

fn spawn_float(
    core_cell: &RefCell<AppCore>, dpi: f32, rect: [i32; 4], topmost: bool, op: u8, mode: FloatMode,
    reg: impl FnOnce(&mut AppCore, HWND),
) -> Option<HWND> {
    let (is_zh, dark, glass, excl) = core_cell.try_borrow().ok().map(|c| (c.config.is_zh(), c.is_dark_theme(), c.config.data.glass, c.config.data.exclude_capture))?;
    let eff_op = if glass && matches!(mode, FloatMode::QuickLook { .. } | FloatMode::SearchBar { .. }) { op.min(226) } else { op };
    let data = FloatWinData::new(core_cell, dpi, is_zh, dark, glass, excl, topmost, eff_op, mode);
    let hwnd = unsafe { create_float_window(core_cell, rect, topmost, eff_op, dark, data)? };
    if let Ok(mut core) = core_cell.try_borrow_mut() { reg(&mut core, hwnd); }
    Some(hwnd)
}

pub fn open_or_focus_memo_window(core_cell: &RefCell<AppCore>, memo_id: &str, anchor: Option<POINT>) {
    let Ok((existing, old_popup, md_opt)) = core_cell.try_borrow().map(|c| (
        c.memo_wins.memos.get(memo_id).copied(),
        c.memo_wins.popup_memo_id.as_ref().filter(|id| id.as_str() != memo_id).and_then(|id| c.memo_wins.memos.get(id).copied()),
        c.state.memos.iter().find(|m| m.id == memo_id && !m.anim.falling).and_then(|m| m.as_memo().cloned()),
    )) else { return };
    unsafe { close_all_opt(old_popup); }
    if let Some(hwnd) = existing { unsafe { show_and_focus_edit(hwnd, Some(usize::MAX)); } return; }
    let Some(md) = md_opt else { return };
    let mon = match (md.pinned_desktop, md.desktop_rect) {
        (true, Some(sr)) => monitor_from_rect(RECT { left: sr.x, top: sr.y, right: sr.x + sr.w.max(200), bottom: sr.y + sr.h.max(120) }),
        _ => anchor.map(monitor_from_point).unwrap_or_else(cursor_monitor),
    };
    let s = mon.scale();
    let (cw, ch) = ((DEFAULT_MEMO_W_DIP * s).round() as i32, (DEFAULT_MEMO_H_DIP * s).round() as i32);
    let rect = match (md.pinned_desktop, md.desktop_rect, anchor) {
        (true, Some(sr), _) => {
            let r = s / (md.desktop_dpi.unwrap_or(mon.dpi as u32) as f32 / 96.0).max(1.0);
            let w = ((sr.w as f32 * r).round() as i32).max((MIN_WIN_W_DIP * s).round() as i32);
            let h = if md.shaded { (HEADER_H_DIP * s).round() as i32 } else { ((sr.h as f32 * r).round() as i32).max((MIN_WIN_H_DIP * s).round() as i32) };
            mon.clamp_rect(sr.x, sr.y, w, h)
        }
        (true, None, _) => [mon.work.right - cw - (28.0 * s) as i32, mon.work.top + (64.0 * s) as i32, cw, ch],
        (false, _, Some(ap)) => mon.clamp_rect(ap.x - cw / 2, ap.y, cw, ch),
        (false, _, None) => [mon.work.left + ((mon.work.right - mon.work.left) - cw) / 2, mon.work.top + (48.0 * s) as i32, cw, ch],
    };
    let topmost = !md.pinned_desktop || md.desktop_topmost;
    let mode = FloatMode::Memo { memo_id: memo_id.to_string(), color_idx: md.color_idx, pinned_desktop: md.pinned_desktop, shaded: md.shaded, restore_h_px: ch, todo_progress: md.todo_progress };
    if let Some(hwnd) = spawn_float(core_cell, mon.dpi, rect, topmost, md.opacity.max(90), mode, |c, h| {
        c.memo_wins.memos.insert(memo_id.to_string(), h);
        if !md.pinned_desktop { c.memo_wins.popup_memo_id = Some(memo_id.to_string()); }
    }) {
        unsafe {
            if !md.pinned_desktop || anchor.is_some() { show_and_focus_edit(hwnd, Some(normalize_crlf(&md.content).encode_utf16().count())); }
            else { let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE); }
        }
    }
}

pub fn close_memo_window(core_cell: &RefCell<AppCore>, memo_id: &str) {
    if let Some(h) = core_cell.try_borrow().ok().and_then(|c| c.memo_wins.memos.get(memo_id).copied()) { unsafe { post_close(h); } }
}

pub fn sync_open_memo_window(core_cell: &RefCell<AppCore>, memo_id: &str) {
    let Ok(Some((hwnd, md))) = core_cell.try_borrow().map(|c| Some((c.memo_wins.memos.get(memo_id).copied()?, c.state.memos.iter().find(|m| m.id == memo_id && !m.anim.falling)?.as_memo()?.clone()))) else { return };
    unsafe {
        if let Some(Ok(mut d)) = data_ref(hwnd).map(|c| c.try_borrow_mut()) {
            let mut chg_col = false;
            if let FloatMode::Memo { color_idx, pinned_desktop, todo_progress, .. } = &mut d.mode {
                if *color_idx != md.color_idx % 4 { *color_idx = md.color_idx % 4; chg_col = true; }
                (*pinned_desktop, *todo_progress) = (md.pinned_desktop, md.todo_progress);
            }
            d.topmost = md.desktop_topmost;
            if chg_col { d.rebuild_gdi(); }
            if normalize_lf(&read_window_text(d.edit_hwnd)) != md.content {
                d.suppress_change = true;
                let w = to_wide_null(&normalize_crlf(&md.content));
                let _ = SetWindowTextW(d.edit_hwnd, PCWSTR(w.as_ptr()));
                d.suppress_change = false;
            }
            invalidate(hwnd, true);
        }
    }
}

pub fn open_pinned_shot_window(core_cell: &RefCell<AppCore>, path: PathBuf, saved: Option<PinnedShotRecord>) {
    let key = normalize_path_key(&path);
    if let Ok(Some(h)) = core_cell.try_borrow().map(|c| c.memo_wins.shots.get(&key).copied()) { unsafe { close_all_opt(Some(h)); } return; }
    let Some(bmp) = load_full_pbgra_from_file(&path) else { return };
    let img = ShotImg::new(path, bmp);
    let mon = saved.as_ref().map(|s| monitor_from_rect(RECT { left: s.rect.x, top: s.rect.y, right: s.rect.x + s.rect.w, bottom: s.rect.y + s.rect.h })).unwrap_or_else(cursor_monitor);
    let s = mon.scale();
    let (rect, topmost, op) = if let Some(sr) = saved {
        (mon.clamp_rect(sr.rect.x, sr.rect.y, sr.rect.w.max(160), sr.rect.h.max(120)), sr.topmost, sr.opacity.max(90))
    } else {
        let w = (img.bmp.width as f32).clamp(240.0 * s, ((mon.work.right - mon.work.left) as f32 * 0.45).min(640.0 * s)) as i32;
        ([mon.work.right - w - (28.0 * s) as i32, mon.work.top + (64.0 * s) as i32, w, (HEADER_H_DIP * s).round() as i32 + img.aspect_h(w)], true, 255)
    };
    if let Some(hwnd) = spawn_float(core_cell, mon.dpi, rect, topmost, op, FloatMode::PinnedShot { key: key.clone(), img }, |c, h| { c.memo_wins.shots.insert(key, h); }) {
        unsafe { let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE); }
    }
}

pub fn open_quicklook_window(core_cell: &RefCell<AppCore>, card_id: &str) {
    let Ok(Some((old, path))) = core_cell.try_borrow().map(|c| Some((c.memo_wins.quicklook_hwnd, c.state.find_card(card_id)?.as_shot()?.path.clone()))) else { return };
    unsafe { close_all_opt(old); }
    let Some(bmp) = load_full_pbgra_from_file(&path) else { return };
    let (img, mon) = (ShotImg::new(path, bmp), cursor_monitor());
    let s = mon.scale();
    let (mw, mh) = (((mon.work.right - mon.work.left) as f32 * 0.72).min(980.0 * s), ((mon.work.bottom - mon.work.top) as f32 * 0.68).min(680.0 * s));
    let sc = (mw / img.bmp.width.max(1) as f32).min(mh / img.bmp.height.max(1) as f32).min(1.0);
    let (cw, ch) = (((img.bmp.width as f32 * sc).round() as i32 + (24.0 * s) as i32).max((380.0 * s) as i32), (img.bmp.height as f32 * sc).round() as i32 + (88.0 * s) as i32);
    let rect = [mon.work.left + ((mon.work.right - mon.work.left) - cw) / 2, mon.work.top + (56.0 * s) as i32, cw, ch];
    if let Some(hwnd) = spawn_float(core_cell, mon.dpi, rect, true, 255, FloatMode::QuickLook { card_id: card_id.to_string(), img }, |c, h| { c.memo_wins.quicklook_hwnd = Some(h); }) {
        unsafe { show_fg(hwnd); if let Some(Ok(mut d)) = data_ref(hwnd).map(|c| c.try_borrow_mut()) { d.sync_backer(hwnd, true); } }
    }
}

pub fn open_search_window(core_cell: &RefCell<AppCore>) {
    let Ok((existing, filter)) = core_cell.try_borrow().map(|c| (c.memo_wins.search_hwnd, c.state.filter)) else { return };
    if let Some(h) = existing { unsafe { show_and_focus_edit(h, None); } return; }
    let mon = cursor_monitor();
    let s = mon.scale();
    let rect = [mon.work.left + (110.0 * s).round() as i32, mon.work.top + (16.0 * s).round() as i32, (340.0 * s).round() as i32, (70.0 * s).round() as i32];
    if let Some(hwnd) = spawn_float(core_cell, mon.dpi, rect, true, 255, FloatMode::SearchBar { active_filter: filter }, |c, h| { c.memo_wins.search_hwnd = Some(h); }) {
        unsafe { show_and_focus_edit(hwnd, None); }
    }
}

pub fn restore_pinned_desktop_windows(core_cell: &RefCell<AppCore>, pinned_shots: Vec<PinnedShotRecord>) {
    let memos: Vec<String> = core_cell.try_borrow().map(|c| c.state.memos.iter().filter(|m| !m.anim.falling && m.as_memo().is_some_and(|d| d.pinned_desktop)).map(|m| m.id.clone()).collect()).unwrap_or_default();
    for id in memos { open_or_focus_memo_window(core_cell, &id, None); }
    for ps in pinned_shots { let p = PathBuf::from(&ps.path); if p.exists() { open_pinned_shot_window(core_cell, p, Some(ps)); } }
}

pub fn refresh_all_themes(core_cell: &RefCell<AppCore>) {
    let Ok((dark, glass, excl, hwnds)) = core_cell.try_borrow().map(|c| (c.is_dark_theme(), c.config.data.glass, c.config.data.exclude_capture, c.memo_wins.memos.values().chain(c.memo_wins.shots.values()).copied().chain(c.memo_wins.quicklook_hwnd).chain(c.memo_wins.search_hwnd).collect::<Vec<_>>())) else { return };
    for hwnd in hwnds {
        unsafe {
            apply_dwm_appearance(hwnd, true, dark);
            set_capture_excluded(hwnd, excl);
            if let Some(Ok(mut d)) = data_ref(hwnd).map(|c| c.try_borrow_mut()) {
                d.dark = dark;
                d.glass = glass;
                d.exclude_capture = excl;
                d.rebuild_gdi();
                if matches!(d.mode, FloatMode::QuickLook { .. } | FloatMode::SearchBar { .. }) {
                    d.opacity = if glass { 226 } else { 255 };
                    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), d.opacity, LWA_ALPHA);
                }
                d.sync_backer(hwnd, true);
            }
            invalidate(hwnd, true);
        }
    }
}
