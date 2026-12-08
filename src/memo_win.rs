use std::cell::RefCell;
use std::collections::HashMap;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, Ellipse,
    EndPaint, FillRect, FrameRect, GetMonitorInfoW, InvalidateRect, MonitorFromPoint,
    MonitorFromRect, MoveToEx, LineTo, RoundRect, SelectObject, SetBkColor, SetBkMode,
    SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH,
    DT_CENTER, DT_SINGLELINE, DT_VCENTER, FF_DONTCARE, FW_NORMAL, FW_SEMIBOLD, HBRUSH, HDC,
    HFONT, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, PAINTSTRUCT,
    PS_SOLID, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    EM_CHARFROMPOS, EM_GETLINE, EM_GETSEL, EM_LINEFROMCHAR, EM_LINEINDEX, EM_LINELENGTH,
    EM_REPLACESEL, EM_SETMARGINS, EM_SETSEL,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, SetFocus, VK_CONTROL, VK_ESCAPE, VK_RETURN, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetCursorPos,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, KillTimer, LoadCursorW,
    LoadIconW, PostMessageW, RegisterClassExW, SendMessageW, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow, CREATESTRUCTW, CS_DBLCLKS,
    EN_CHANGE, ES_AUTOVSCROLL, ES_MULTILINE, ES_NOHIDESEL, ES_WANTRETURN, GWLP_USERDATA,
    GWLP_WNDPROC, HMENU, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT,
    HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW,
    IDI_APPLICATION, MINMAXINFO, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SWP_SHOWWINDOW, SW_SHOWNORMAL, WA_INACTIVE, WINDOW_STYLE, WM_ACTIVATE,
    WM_CHAR, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLOREDIT, WM_DPICHANGED, WM_EXITSIZEMOVE,
    WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_NCCALCSIZE, WM_NCDESTROY,
    WM_NCHITTEST, WM_PAINT, WM_SETFONT, WM_SIZE, WM_TIMER, WNDCLASSEXW, WNDPROC, WS_CAPTION,
    WS_CHILD, WS_CLIPCHILDREN, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_THICKFRAME,
    WS_VISIBLE, WS_VSCROLL,
};

const WM_MOUSELEAVE: u32 = 0x02A3;
const ID_TIMER_COPIED_FLASH: usize = 301;

const HEADER_H_DIP: f32 = 34.0;
const RESIZE_BORDER_DIP: f32 = 6.0;
const MIN_WIN_W_DIP: f32 = 268.0;
const MIN_WIN_H_DIP: f32 = 172.0;
const DEFAULT_WIN_W_DIP: f32 = 290.0;
const DEFAULT_WIN_H_DIP: f32 = 236.0;

use crate::app::AppCore;
use crate::memo::{
    checklist_prefix_utf16_len, memo_palette, normalize_crlf, normalize_lf, rgb_to_colorref,
    toggle_or_add_todo_prefix, toggle_single_checklist_line, DesktopRect,
};
use crate::panel::{clamp_panel_scroll, ensure_anim_running, render_and_present, sync_selection_hotkeys};
use crate::sound;

#[derive(Default)]
pub struct MemoWinManager {
    pub windows: HashMap<String, HWND>,
    pub popup_memo_id: Option<String>,
}

impl MemoWinManager {
    pub fn has_popup_open(&self) -> bool {
        self.popup_memo_id
            .as_ref()
            .and_then(|id| self.windows.get(id))
            .map(|h| !h.0.is_null())
            .unwrap_or(false)
    }

    pub fn any_focused(&self) -> bool {
        unsafe {
            let fg = windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow();
            if fg.0.is_null() {
                return false;
            }
            for &hwnd in self.windows.values() {
                if hwnd == fg || windows::Win32::UI::WindowsAndMessaging::IsChild(hwnd, fg).as_bool() {
                    return true;
                }
            }
            false
        }
    }

    pub fn take_all_hwnds(&mut self) -> Vec<HWND> {
        self.popup_memo_id = None;
        self.windows.drain().map(|(_, h)| h).collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeaderBtn {
    Color,
    Todo,
    Copy,
    Pin,
    Topmost,
    Close,
}

struct EditHookInfo {
    orig_proc: WNDPROC,
    parent_hwnd: HWND,
}

thread_local! {
    static EDIT_HOOKS: RefCell<HashMap<isize, EditHookInfo>> = RefCell::new(HashMap::new());
}

struct MemoWinData {
    core_ptr: *const RefCell<AppCore>,
    memo_id: String,
    is_zh: bool,
    color_idx: u8,
    pinned_desktop: bool,
    desktop_topmost: bool,
    dpi: f32,
    edit_hwnd: HWND,
    main_font: HFONT,
    btn_font: HFONT,
    bg_brush: HBRUSH,
    hovered_btn: Option<HeaderBtn>,
    copied_flash: bool,
    suppress_change: bool,
    suppress_deactivate: bool,
    tracking_leave: bool,
}

impl MemoWinData {
    fn scale(&self) -> f32 {
        (self.dpi / 96.0).max(1.0)
    }

    fn dip(&self, v: f32) -> i32 {
        (v * self.scale()).round() as i32
    }

    unsafe fn rebuild_gdi_resources(&mut self) {
        if !self.main_font.0.is_null() {
            let _ = DeleteObject(HGDIOBJ(self.main_font.0));
        }
        if !self.btn_font.0.is_null() {
            let _ = DeleteObject(HGDIOBJ(self.btn_font.0));
        }
        if !self.bg_brush.0.is_null() {
            let _ = DeleteObject(HGDIOBJ(self.bg_brush.0));
        }

        let face = if self.is_zh { "Microsoft YaHei UI" } else { "Segoe UI" };
        let face_w = to_wide_null(face);
        let s = self.scale();
        self.main_font = CreateFontW(
            -((14.5 * s).round() as i32),
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            PCWSTR(face_w.as_ptr()),
        );
        self.btn_font = CreateFontW(
            -((12.0 * s).round() as i32),
            0,
            0,
            0,
            FW_SEMIBOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            PCWSTR(face_w.as_ptr()),
        );
        let p = memo_palette(self.color_idx);
        self.bg_brush = CreateSolidBrush(COLORREF(rgb_to_colorref(p.bg_top)));

        if !self.edit_hwnd.0.is_null() {
            let _ = SendMessageW(
                self.edit_hwnd,
                WM_SETFONT,
                WPARAM(self.main_font.0 as usize),
                LPARAM(1),
            );
            let _ = InvalidateRect(self.edit_hwnd, None, true);
        }
    }
}

impl Drop for MemoWinData {
    fn drop(&mut self) {
        unsafe {
            if !self.main_font.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(self.main_font.0));
            }
            if !self.btn_font.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(self.btn_font.0));
            }
            if !self.bg_brush.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(self.bg_brush.0));
            }
        }
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn header_buttons_rects(client_w: i32, data: &MemoWinData) -> Vec<(HeaderBtn, RECT)> {
    let d = |v: f32| data.dip(v);
    let top = d(6.0);
    let bot = d(28.0);
    let mut out = Vec::with_capacity(6);

    // Left group
    let col_r = RECT {
        left: d(10.0),
        top,
        right: d(32.0),
        bottom: bot,
    };
    out.push((HeaderBtn::Color, col_r));

    let todo_r = RECT {
        left: d(36.0),
        top,
        right: d(92.0),
        bottom: bot,
    };
    out.push((HeaderBtn::Todo, todo_r));

    // Right group (growing leftward)
    let mut rx = client_w - d(8.0);
    let close_w = d(22.0);
    out.push((
        HeaderBtn::Close,
        RECT {
            left: rx - close_w,
            top,
            right: rx,
            bottom: bot,
        },
    ));
    rx -= close_w + d(4.0);

    let pin_w = d(50.0);
    out.push((
        HeaderBtn::Pin,
        RECT {
            left: rx - pin_w,
            top,
            right: rx,
            bottom: bot,
        },
    ));
    rx -= pin_w + d(4.0);

    if data.pinned_desktop {
        let top_w = d(38.0);
        out.push((
            HeaderBtn::Topmost,
            RECT {
                left: rx - top_w,
                top,
                right: rx,
                bottom: bot,
            },
        ));
        rx -= top_w + d(4.0);
    }

    let copy_w = d(38.0);
    out.push((
        HeaderBtn::Copy,
        RECT {
            left: rx - copy_w,
            top,
            right: rx,
            bottom: bot,
        },
    ));

    out
}

fn hit_test_header_btn(client_w: i32, pt: POINT, data: &MemoWinData) -> Option<HeaderBtn> {
    for (btn, r) in header_buttons_rects(client_w, data) {
        if pt.x >= r.left && pt.x <= r.right && pt.y >= r.top && pt.y <= r.bottom {
            return Some(btn);
        }
    }
    None
}

unsafe fn layout_edit_child(hwnd: HWND, data: &MemoWinData) {
    if data.edit_hwnd.0.is_null() {
        return;
    }
    let mut rc = RECT::default();
    let _ = GetClientRect(hwnd, &mut rc);
    let hdr_h = data.dip(HEADER_H_DIP);
    let bdr = data.dip(1.0).max(1);
    let bot_pad = data.dip(5.0);
    let _ = SetWindowPos(
        data.edit_hwnd,
        None,
        bdr,
        hdr_h,
        (rc.right - bdr * 2).max(40),
        (rc.bottom - hdr_h - bot_pad).max(30),
        SWP_NOZORDER | SWP_NOACTIVATE,
    );
    let margin = data.dip(10.0) as usize;
    let packed = (margin & 0xFFFF) | ((margin & 0xFFFF) << 16);
    const EC_LEFTMARGIN_FLAG: usize = 0x0001;
    const EC_RIGHTMARGIN_FLAG: usize = 0x0002;
    let _ = SendMessageW(
        data.edit_hwnd,
        EM_SETMARGINS,
        WPARAM(EC_LEFTMARGIN_FLAG | EC_RIGHTMARGIN_FLAG),
        LPARAM(packed as isize),
    );
}

unsafe fn read_window_text_utf8(hwnd: HWND) -> String {
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len as usize) + 1];
    let copied = GetWindowTextW(hwnd, &mut buf);
    String::from_utf16_lossy(&buf[..copied as usize])
}

unsafe fn read_edit_line(edit_hwnd: HWND, line_idx: isize) -> String {
    let ch_start = SendMessageW(edit_hwnd, EM_LINEINDEX, WPARAM(line_idx as usize), LPARAM(0)).0;
    let ch_len = SendMessageW(edit_hwnd, EM_LINELENGTH, WPARAM(ch_start as usize), LPARAM(0)).0;
    if ch_len <= 0 {
        return String::new();
    }
    let cap = (ch_len as usize).max(4) + 2;
    let mut buf = vec![0u16; cap];
    buf[0] = (cap - 1) as u16;
    let copied = SendMessageW(
        edit_hwnd,
        EM_GETLINE,
        WPARAM(line_idx as usize),
        LPARAM(buf.as_mut_ptr() as isize),
    )
    .0 as usize;
    String::from_utf16_lossy(&buf[..copied.min(cap)])
}

unsafe fn replace_edit_line(edit_hwnd: HWND, line_idx: isize, new_line: &str, place_caret_end: bool) {
    let start = SendMessageW(edit_hwnd, EM_LINEINDEX, WPARAM(line_idx as usize), LPARAM(0)).0;
    let len = SendMessageW(edit_hwnd, EM_LINELENGTH, WPARAM(start as usize), LPARAM(0)).0;
    let end = start + len;
    let wide = to_wide_null(new_line);
    let _ = SendMessageW(edit_hwnd, EM_SETSEL, WPARAM(start as usize), LPARAM(end));
    let _ = SendMessageW(
        edit_hwnd,
        EM_REPLACESEL,
        WPARAM(1),
        LPARAM(wide.as_ptr() as isize),
    );
    if place_caret_end {
        let new_len = new_line.encode_utf16().count() as isize;
        let _ = SendMessageW(
            edit_hwnd,
            EM_SETSEL,
            WPARAM((start + new_len) as usize),
            LPARAM(start + new_len),
        );
    }
}

unsafe fn toggle_current_line_todo(edit_hwnd: HWND) {
    let mut sel_start: u32 = 0;
    let mut sel_end: u32 = 0;
    let _ = SendMessageW(
        edit_hwnd,
        EM_GETSEL,
        WPARAM(&mut sel_start as *mut u32 as usize),
        LPARAM(&mut sel_end as *mut u32 as isize),
    );
    let line_idx = SendMessageW(edit_hwnd, EM_LINEFROMCHAR, WPARAM(sel_start as usize), LPARAM(0)).0;
    let line_txt = read_edit_line(edit_hwnd, line_idx);
    let updated = toggle_or_add_todo_prefix(&line_txt);
    replace_edit_line(edit_hwnd, line_idx, &updated, true);
}

unsafe extern "system" fn edit_sub_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let hook = EDIT_HOOKS.with(|m| {
        m.try_borrow()
            .ok()
            .and_then(|map| map.get(&(hwnd.0 as isize)).map(|info| (info.orig_proc, info.parent_hwnd)))
    });
    let Some((orig_proc, parent_hwnd)) = hook else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };

    if msg == WM_NCDESTROY {
        let _ = EDIT_HOOKS.with(|m| {
            m.try_borrow_mut()
                .map(|mut map| map.remove(&(hwnd.0 as isize)))
        });
        return CallWindowProcW(orig_proc, hwnd, msg, wparam, lparam);
    }

    match msg {
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            let ctrl = (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
            let shift = (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;

            if ctrl && vk == 0x41 {
                // Ctrl+A select all
                let _ = SendMessageW(hwnd, EM_SETSEL, WPARAM(0), LPARAM(-1isize));
                return LRESULT(0);
            }
            if ctrl && (vk == 0x4C || vk == VK_RETURN.0) {
                // Ctrl+L or Ctrl+Enter toggles todo item on current line
                toggle_current_line_todo(hwnd);
                return LRESULT(0);
            }
            if !ctrl && !shift && vk == VK_ESCAPE.0 {
                // Escape closes popup editor (does not close pinned desktop notes)
                let ptr = GetWindowLongPtrW(parent_hwnd, GWLP_USERDATA) as *const MemoWinData;
                if !ptr.is_null() && !(*ptr).pinned_desktop {
                    let _ = PostMessageW(parent_hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                    return LRESULT(0);
                }
            }
        }

        WM_CHAR => {
            let ch = wparam.0 as u32;
            let ctrl = (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
            if ch == 10 && ctrl {
                // Suppress Ctrl+Enter LF char
                return LRESULT(0);
            }
            if ch == 13 && !ctrl {
                // Smart Enter continuation for checklist lines
                let mut sel_start: u32 = 0;
                let mut sel_end: u32 = 0;
                let _ = SendMessageW(
                    hwnd,
                    EM_GETSEL,
                    WPARAM(&mut sel_start as *mut u32 as usize),
                    LPARAM(&mut sel_end as *mut u32 as isize),
                );
                if sel_start == sel_end {
                    let line_idx = SendMessageW(hwnd, EM_LINEFROMCHAR, WPARAM(sel_start as usize), LPARAM(0)).0;
                    let line_start = SendMessageW(hwnd, EM_LINEINDEX, WPARAM(line_idx as usize), LPARAM(0)).0;
                    let line_txt = read_edit_line(hwnd, line_idx);
                    if let Some((plen, _)) = checklist_prefix_utf16_len(&line_txt) {
                        let caret_col = (sel_start as isize - line_start).max(0) as usize;
                        if caret_col >= plen {
                            let utf16_line: Vec<u16> = line_txt.encode_utf16().collect();
                            let after = String::from_utf16_lossy(&utf16_line[plen.min(utf16_line.len())..]);
                            if after.trim().is_empty() {
                                // Empty todo line -> clear prefix cleanly
                                replace_edit_line(hwnd, line_idx, "", true);
                                return LRESULT(0);
                            } else {
                                let ins = to_wide_null("\r\n☐ ");
                                let _ = SendMessageW(
                                    hwnd,
                                    EM_REPLACESEL,
                                    WPARAM(1),
                                    LPARAM(ins.as_ptr() as isize),
                                );
                                return LRESULT(0);
                            }
                        }
                    }
                }
            }
        }

        WM_LBUTTONDOWN => {
            let res = SendMessageW(hwnd, EM_CHARFROMPOS, WPARAM(0), lparam).0 as usize;
            let ch_idx = (res & 0xFFFF) as isize;
            let line_idx = SendMessageW(hwnd, EM_LINEFROMCHAR, WPARAM(ch_idx as usize), LPARAM(0)).0;
            let line_start = SendMessageW(hwnd, EM_LINEINDEX, WPARAM(line_idx as usize), LPARAM(0)).0;
            let line_txt = read_edit_line(hwnd, line_idx);
            if let Some((plen, _)) = checklist_prefix_utf16_len(&line_txt) {
                let col = (ch_idx - line_start).max(0) as usize;
                // Trigger toggle when clicking the checkbox prefix
                if col <= plen {
                    if let Some(updated) = toggle_single_checklist_line(&line_txt) {
                        let prev_caret = ch_idx;
                        replace_edit_line(hwnd, line_idx, &updated, false);
                        let _ = SendMessageW(hwnd, EM_SETSEL, WPARAM(prev_caret as usize), LPARAM(prev_caret));
                        return LRESULT(0);
                    }
                }
            }
        }

        _ => {}
    }

    CallWindowProcW(orig_proc, hwnd, msg, wparam, lparam)
}

unsafe fn paint_memo_window(hwnd: HWND, data: &MemoWinData) {
    let mut ps = PAINTSTRUCT::default();
    let hdc: HDC = BeginPaint(hwnd, &mut ps);
    let mut rc = RECT::default();
    let _ = GetClientRect(hwnd, &mut rc);
    let p = memo_palette(data.color_idx);

    // 1. Paper body background
    FillRect(hdc, &rc, data.bg_brush);

    // 2. Header band background
    let hdr_h = data.dip(HEADER_H_DIP);
    let hdr_rect = RECT {
        left: 0,
        top: 0,
        right: rc.right,
        bottom: hdr_h,
    };
    let hdr_brush = CreateSolidBrush(COLORREF(rgb_to_colorref(p.header)));
    FillRect(hdc, &hdr_rect, hdr_brush);
    let _ = DeleteObject(HGDIOBJ(hdr_brush.0));

    // 3. Divider line under header & crisp outer border
    let div_pen = CreatePen(PS_SOLID, data.dip(1.0).max(1), COLORREF(rgb_to_colorref(p.border)));
    let old_pen = SelectObject(hdc, HGDIOBJ(div_pen.0));
    let _ = MoveToEx(hdc, 0, hdr_h - 1, None);
    let _ = LineTo(hdc, rc.right, hdr_h - 1);
    SelectObject(hdc, old_pen);
    let _ = DeleteObject(HGDIOBJ(div_pen.0));

    let bdr_brush = CreateSolidBrush(COLORREF(rgb_to_colorref(p.border)));
    FrameRect(hdc, &rc, bdr_brush);
    let _ = DeleteObject(HGDIOBJ(bdr_brush.0));

    // 4. Header Buttons
    let old_font = SelectObject(hdc, HGDIOBJ(data.btn_font.0));
    let _ = SetBkMode(hdc, TRANSPARENT);
    let hover_brush = CreateSolidBrush(COLORREF(rgb_to_colorref(p.fold)));
    let accent_brush = CreateSolidBrush(COLORREF(rgb_to_colorref(p.accent)));
    let border_pen = CreatePen(PS_SOLID, data.dip(1.0).max(1), COLORREF(rgb_to_colorref(p.border)));
    let null_pen = windows::Win32::Graphics::Gdi::GetStockObject(windows::Win32::Graphics::Gdi::NULL_PEN);

    for (btn, r) in header_buttons_rects(rc.right, data) {
        let is_hov = data.hovered_btn == Some(btn);
        let rad = data.dip(6.0);

        match btn {
            HeaderBtn::Color => {
                if is_hov {
                    let old_p = SelectObject(hdc, null_pen);
                    let old_b = SelectObject(hdc, HGDIOBJ(hover_brush.0));
                    let _ = RoundRect(hdc, r.left, r.top, r.right, r.bottom, rad, rad);
                    SelectObject(hdc, old_b);
                    SelectObject(hdc, old_p);
                }
                let cx = (r.left + r.right) / 2;
                let cy = (r.top + r.bottom) / 2;
                let sr = data.dip(6.0);
                let old_p = SelectObject(hdc, HGDIOBJ(border_pen.0));
                let old_b = SelectObject(hdc, HGDIOBJ(accent_brush.0));
                let _ = Ellipse(hdc, cx - sr, cy - sr, cx + sr, cy + sr);
                SelectObject(hdc, old_b);
                SelectObject(hdc, old_p);
            }
            HeaderBtn::Todo => {
                let old_p = SelectObject(hdc, HGDIOBJ(border_pen.0));
                let old_b = SelectObject(
                    hdc,
                    HGDIOBJ(if is_hov { hover_brush.0 } else { data.bg_brush.0 }),
                );
                let _ = RoundRect(hdc, r.left, r.top, r.right, r.bottom, rad, rad);
                SelectObject(hdc, old_b);
                SelectObject(hdc, old_p);
                SetTextColor(hdc, COLORREF(rgb_to_colorref(p.text)));
                let mut tr = r;
                let wtxt = to_wide_null(if data.is_zh { "+ 待办" } else { "+ Todo" });
                DrawTextW(
                    hdc,
                    &mut wtxt[..wtxt.len() - 1].to_vec(),
                    &mut tr,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }
            HeaderBtn::Copy => {
                if is_hov || data.copied_flash {
                    let old_p = SelectObject(hdc, null_pen);
                    let fill_b = if data.copied_flash {
                        CreateSolidBrush(COLORREF(0x00D8_F0DC))
                    } else {
                        hover_brush
                    };
                    let old_b = SelectObject(hdc, HGDIOBJ(fill_b.0));
                    let _ = RoundRect(hdc, r.left, r.top, r.right, r.bottom, rad, rad);
                    SelectObject(hdc, old_b);
                    SelectObject(hdc, old_p);
                    if data.copied_flash {
                        let _ = DeleteObject(HGDIOBJ(fill_b.0));
                    }
                }
                SetTextColor(
                    hdc,
                    COLORREF(if data.copied_flash {
                        0x002E_7D19
                    } else {
                        rgb_to_colorref(p.text)
                    }),
                );
                let mut tr = r;
                let lbl = if data.copied_flash {
                    if data.is_zh { "已复" } else { "Done" }
                } else if data.is_zh {
                    "复制"
                } else {
                    "Copy"
                };
                let mut w = lbl.encode_utf16().collect::<Vec<u16>>();
                DrawTextW(hdc, &mut w, &mut tr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            }
            HeaderBtn::Pin => {
                if is_hov || data.pinned_desktop {
                    let old_p = SelectObject(hdc, null_pen);
                    let old_b = SelectObject(
                        hdc,
                        HGDIOBJ(if data.pinned_desktop {
                            accent_brush.0
                        } else {
                            hover_brush.0
                        }),
                    );
                    let _ = RoundRect(hdc, r.left, r.top, r.right, r.bottom, rad, rad);
                    SelectObject(hdc, old_b);
                    SelectObject(hdc, old_p);
                }
                SetTextColor(
                    hdc,
                    COLORREF(if data.pinned_desktop {
                        0x00FF_FFFF
                    } else {
                        rgb_to_colorref(p.text)
                    }),
                );
                let mut tr = r;
                let lbl = if data.pinned_desktop {
                    if data.is_zh { "收回" } else { "Unpin" }
                } else if data.is_zh {
                    "贴桌面"
                } else {
                    "Pin"
                };
                let mut w = lbl.encode_utf16().collect::<Vec<u16>>();
                DrawTextW(hdc, &mut w, &mut tr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            }
            HeaderBtn::Topmost => {
                if is_hov || data.desktop_topmost {
                    let old_p = SelectObject(hdc, null_pen);
                    let old_b = SelectObject(
                        hdc,
                        HGDIOBJ(if data.desktop_topmost && !is_hov {
                            data.bg_brush.0
                        } else {
                            hover_brush.0
                        }),
                    );
                    let _ = RoundRect(hdc, r.left, r.top, r.right, r.bottom, rad, rad);
                    SelectObject(hdc, old_b);
                    SelectObject(hdc, old_p);
                }
                SetTextColor(
                    hdc,
                    COLORREF(if data.desktop_topmost {
                        rgb_to_colorref(p.accent)
                    } else {
                        rgb_to_colorref(p.subtext)
                    }),
                );
                let mut tr = r;
                let lbl = if data.is_zh { "置顶" } else { "Top" };
                let mut w = lbl.encode_utf16().collect::<Vec<u16>>();
                DrawTextW(hdc, &mut w, &mut tr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            }
            HeaderBtn::Close => {
                if is_hov {
                    let old_p = SelectObject(hdc, null_pen);
                    let del_b = CreateSolidBrush(COLORREF(0x00DC_D8F8));
                    let old_b = SelectObject(hdc, HGDIOBJ(del_b.0));
                    let _ = RoundRect(hdc, r.left, r.top, r.right, r.bottom, rad, rad);
                    SelectObject(hdc, old_b);
                    SelectObject(hdc, old_p);
                    let _ = DeleteObject(HGDIOBJ(del_b.0));
                }
                SetTextColor(
                    hdc,
                    COLORREF(if is_hov { 0x0028_28C8 } else { rgb_to_colorref(p.subtext) }),
                );
                let mut tr = r;
                let mut w = "×".encode_utf16().collect::<Vec<u16>>();
                DrawTextW(hdc, &mut w, &mut tr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            }
        }
    }

    SelectObject(hdc, old_font);
    let _ = DeleteObject(HGDIOBJ(hover_brush.0));
    let _ = DeleteObject(HGDIOBJ(accent_brush.0));
    let _ = DeleteObject(HGDIOBJ(border_pen.0));
    let _ = EndPaint(hwnd, &ps);
}

unsafe fn sync_core_from_edit(data: &MemoWinData) -> String {
    let raw = read_window_text_utf8(data.edit_hwnd);
    let lf = normalize_lf(&raw);
    let core_cell = &*data.core_ptr;
    if let Ok(mut core) = core_cell.try_borrow_mut() {
        if core.state.update_memo_content(&data.memo_id, lf.clone()) {
            core.save_notes();
            if core.panel.is_revealed {
                render_and_present(&mut core);
            }
        }
    }
    lf
}

unsafe extern "system" fn memo_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CREATE {
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        return LRESULT(0);
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut MemoWinData;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let data = &mut *ptr;

    match msg {
        WM_NCCALCSIZE => {
            if wparam.0 != 0 {
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }

        WM_GETMINMAXINFO => {
            let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
            mmi.ptMinTrackSize.x = data.dip(MIN_WIN_W_DIP);
            mmi.ptMinTrackSize.y = data.dip(MIN_WIN_H_DIP);
            LRESULT(0)
        }

        WM_NCHITTEST => {
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);

            let b = data.dip(RESIZE_BORDER_DIP);
            let left = pt.x < b;
            let right = pt.x >= rc.right - b;
            let top = pt.y < b;
            let bottom = pt.y >= rc.bottom - b;

            if top && left {
                return LRESULT(HTTOPLEFT as isize);
            }
            if top && right {
                return LRESULT(HTTOPRIGHT as isize);
            }
            if bottom && left {
                return LRESULT(HTBOTTOMLEFT as isize);
            }
            if bottom && right {
                return LRESULT(HTBOTTOMRIGHT as isize);
            }
            if left {
                return LRESULT(HTLEFT as isize);
            }
            if right {
                return LRESULT(HTRIGHT as isize);
            }
            if top {
                return LRESULT(HTTOP as isize);
            }
            if bottom {
                return LRESULT(HTBOTTOM as isize);
            }

            let hdr_h = data.dip(HEADER_H_DIP);
            if pt.y < hdr_h {
                if hit_test_header_btn(rc.right, pt, data).is_some() {
                    return LRESULT(HTCLIENT as isize);
                }
                return LRESULT(HTCAPTION as isize);
            }
            LRESULT(HTCLIENT as isize)
        }

        WM_SIZE => {
            layout_edit_child(hwnd, data);
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }

        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as u32 as f32;
            if new_dpi >= 96.0 {
                data.dpi = new_dpi;
                data.rebuild_gdi_resources();
            }
            let suggested = &*(lparam.0 as *const RECT);
            let _ = SetWindowPos(
                hwnd,
                None,
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            layout_edit_child(hwnd, data);
            let _ = InvalidateRect(hwnd, None, true);
            LRESULT(0)
        }

        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as *mut _);
            let p = memo_palette(data.color_idx);
            SetTextColor(hdc, COLORREF(rgb_to_colorref(p.text)));
            SetBkColor(hdc, COLORREF(rgb_to_colorref(p.bg_top)));
            LRESULT(data.bg_brush.0 as isize)
        }

        WM_PAINT => {
            paint_memo_window(hwnd, data);
            LRESULT(0)
        }

        WM_MOUSEMOVE => {
            if !data.tracking_leave {
                let mut tme = windows::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<windows::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT>() as u32,
                    dwFlags: windows::Win32::UI::Input::KeyboardAndMouse::TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::TrackMouseEvent(&mut tme);
                data.tracking_leave = true;
            }
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let hit = hit_test_header_btn(rc.right, pt, data);
            if hit != data.hovered_btn {
                data.hovered_btn = hit;
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }

        WM_MOUSELEAVE => {
            data.tracking_leave = false;
            if data.hovered_btn.take().is_some() {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }

        WM_LBUTTONDOWN => {
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let Some(btn) = hit_test_header_btn(rc.right, pt, data) else {
                return LRESULT(0);
            };
            let core_cell = &*data.core_ptr;

            match btn {
                HeaderBtn::Color => {
                    data.color_idx = (data.color_idx + 1) % 4;
                    data.rebuild_gdi_resources();
                    let _ = InvalidateRect(hwnd, None, true);
                    if let Ok(mut core) = core_cell.try_borrow_mut() {
                        if core.state.set_memo_color(&data.memo_id, data.color_idx) {
                            core.save_notes();
                            if core.panel.is_revealed {
                                render_and_present(&mut core);
                            }
                        }
                    }
                    let _ = SetFocus(data.edit_hwnd);
                }
                HeaderBtn::Todo => {
                    toggle_current_line_todo(data.edit_hwnd);
                    let _ = SetFocus(data.edit_hwnd);
                }
                HeaderBtn::Copy => {
                    let _ = sync_core_from_edit(data);
                    if let Ok(mut core) = core_cell.try_borrow_mut() {
                        core.copy_memo(&data.memo_id);
                        if core.panel.is_revealed {
                            render_and_present(&mut core);
                            ensure_anim_running(&mut core.panel);
                        }
                    }
                    data.copied_flash = true;
                    SetTimer(hwnd, ID_TIMER_COPIED_FLASH, 1100, None);
                    let _ = InvalidateRect(hwnd, None, false);
                    let _ = SetFocus(data.edit_hwnd);
                }
                HeaderBtn::Pin => {
                    let next_pinned = !data.pinned_desktop;
                    if next_pinned {
                        let mut wr = RECT::default();
                        let _ = GetWindowRect(hwnd, &mut wr);
                        let dr = DesktopRect {
                            x: wr.left,
                            y: wr.top,
                            w: wr.right - wr.left,
                            h: wr.bottom - wr.top,
                        };
                        data.pinned_desktop = true;
                        let topmost = data.desktop_topmost;
                        data.suppress_deactivate = true;
                        let insert_after = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
                        let _ = SetWindowPos(
                            hwnd,
                            insert_after,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                        );
                        data.suppress_deactivate = false;
                        if let Ok(mut core) = core_cell.try_borrow_mut() {
                            if core.memo_wins.popup_memo_id.as_deref() == Some(data.memo_id.as_str()) {
                                core.memo_wins.popup_memo_id = None;
                            }
                            let _ = core.state.set_memo_pinned(&data.memo_id, true);
                            let _ = core.state.set_memo_desktop_rect(&data.memo_id, dr);
                            core.save_notes();
                            sound::play_tink(core.config.data.sound_on);
                            if core.panel.is_revealed {
                                render_and_present(&mut core);
                            }
                        }
                        let _ = InvalidateRect(hwnd, None, false);
                        let _ = SetFocus(data.edit_hwnd);
                    } else {
                        // Unpin from desktop back onto the top rope
                        let _ = sync_core_from_edit(data);
                        data.pinned_desktop = false;
                        if let Ok(mut core) = core_cell.try_borrow_mut() {
                            let _ = core.state.set_memo_pinned(&data.memo_id, false);
                            core.save_notes();
                            sound::play_pop(core.config.data.sound_on);
                            if core.panel.is_revealed {
                                render_and_present(&mut core);
                            }
                        }
                        let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
                HeaderBtn::Topmost => {
                    data.desktop_topmost = !data.desktop_topmost;
                    let insert_after = if data.desktop_topmost {
                        HWND_TOPMOST
                    } else {
                        HWND_NOTOPMOST
                    };
                    data.suppress_deactivate = true;
                    let _ = SetWindowPos(
                        hwnd,
                        insert_after,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                    data.suppress_deactivate = false;
                    if let Ok(mut core) = core_cell.try_borrow_mut() {
                        let _ = core.state.set_memo_topmost(&data.memo_id, data.desktop_topmost);
                        core.save_notes();
                    }
                    let _ = InvalidateRect(hwnd, None, false);
                    let _ = SetFocus(data.edit_hwnd);
                }
                HeaderBtn::Close => {
                    if data.pinned_desktop {
                        // Closing a desktop sticky safely unpins it back to top rope without deleting user's note
                        let _ = sync_core_from_edit(data);
                        if let Ok(mut core) = core_cell.try_borrow_mut() {
                            let _ = core.state.set_memo_pinned(&data.memo_id, false);
                            core.save_notes();
                            if core.panel.is_revealed {
                                render_and_present(&mut core);
                            }
                        }
                        data.pinned_desktop = false;
                    }
                    let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            LRESULT(0)
        }

        WM_COMMAND => {
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            if code == EN_CHANGE && !data.suppress_change {
                let _ = sync_core_from_edit(data);
            }
            LRESULT(0)
        }

        WM_TIMER => {
            if wparam.0 == ID_TIMER_COPIED_FLASH {
                let _ = KillTimer(hwnd, ID_TIMER_COPIED_FLASH);
                data.copied_flash = false;
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }

        WM_EXITSIZEMOVE => {
            if data.pinned_desktop {
                let mut wr = RECT::default();
                let _ = GetWindowRect(hwnd, &mut wr);
                let dr = DesktopRect {
                    x: wr.left,
                    y: wr.top,
                    w: wr.right - wr.left,
                    h: wr.bottom - wr.top,
                };
                let core_cell = &*data.core_ptr;
                if let Ok(mut core) = core_cell.try_borrow_mut() {
                    if core.state.set_memo_desktop_rect(&data.memo_id, dr) {
                        core.save_notes();
                    }
                }
            }
            LRESULT(0)
        }

        WM_ACTIVATE => {
            let active_state = (wparam.0 & 0xFFFF) as u32;
            let core_cell = &*data.core_ptr;
            if active_state == WA_INACTIVE {
                if !data.pinned_desktop && !data.suppress_deactivate {
                    let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            } else if let Ok(mut core) = core_cell.try_borrow_mut() {
                if core.state.has_any_selection() {
                    core.state.clear_all_selections();
                    if core.panel.is_revealed {
                        render_and_present(&mut core);
                    }
                }
                sync_selection_hotkeys(&mut core);
            }
            LRESULT(0)
        }

        WM_CLOSE => {
            let latest = sync_core_from_edit(data);
            let core_cell = &*data.core_ptr;
            if let Ok(mut core) = core_cell.try_borrow_mut() {
                if !data.pinned_desktop && latest.trim().is_empty() {
                    let _ = core.state.remove_memo_immediately(&data.memo_id);
                    core.save_notes();
                }
                core.memo_wins.windows.remove(&data.memo_id);
                if core.memo_wins.popup_memo_id.as_deref() == Some(data.memo_id.as_str()) {
                    core.memo_wins.popup_memo_id = None;
                }
                if core.panel.is_revealed {
                    clamp_panel_scroll(&mut core);
                    render_and_present(&mut core);
                }
                sync_selection_hotkeys(&mut core);
            }
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }

        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }

        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn query_monitor_work_and_dpi(anchor: Option<POINT>, saved: Option<DesktopRect>) -> (RECT, f32) {
    let hmon = if let Some(sr) = saved {
        let r = RECT {
            left: sr.x,
            top: sr.y,
            right: sr.x + sr.w.max(200),
            bottom: sr.y + sr.h.max(150),
        };
        MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST)
    } else {
        let pt = anchor.unwrap_or_else(|| {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            p
        });
        MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
    };

    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let work = if GetMonitorInfoW(hmon, &mut mi).as_bool() {
        mi.rcWork
    } else {
        RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        }
    };
    let mut dpi_x = 96u32;
    let mut dpi_y = 96u32;
    let dpi = if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok()
        && dpi_x >= 96
    {
        dpi_x as f32
    } else {
        96.0
    };
    (work, dpi)
}

unsafe fn ensure_memo_class_registered() -> windows::core::Result<HINSTANCE> {
    let hmod = GetModuleHandleW(None)?;
    let hinst: HINSTANCE = hmod.into();
    let class_name = w!("ClipLineMemoWinClass");

    #[allow(clippy::manual_dangling_ptr)]
    const ICON_RES_ID: PCWSTR = PCWSTR(1usize as *const u16);
    let hicon = LoadIconW(hinst, ICON_RES_ID)
        .or_else(|_| LoadIconW(None, IDI_APPLICATION))
        .unwrap_or_default();

    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_DBLCLKS,
        lpfnWndProc: Some(memo_wnd_proc),
        hInstance: hinst,
        hIcon: hicon,
        hIconSm: hicon,
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
        hbrBackground: HBRUSH::default(),
        lpszClassName: class_name,
        ..Default::default()
    };
    RegisterClassExW(&wc);
    Ok(hinst)
}

struct SpawnMemoSpec {
    memo_id: String,
    content: String,
    color_idx: u8,
    pinned_desktop: bool,
    desktop_topmost: bool,
    saved_rect: Option<DesktopRect>,
    is_zh: bool,
    anchor_screen: Option<POINT>,
}

unsafe fn spawn_memo_window(
    core_cell: &RefCell<AppCore>,
    spec: SpawnMemoSpec,
) -> Option<HWND> {
    let SpawnMemoSpec {
        memo_id,
        content,
        color_idx,
        pinned_desktop,
        desktop_topmost,
        saved_rect,
        is_zh,
        anchor_screen,
    } = spec;
    let hinst = ensure_memo_class_registered().ok()?;
    let (work, dpi) = query_monitor_work_and_dpi(anchor_screen, if pinned_desktop { saved_rect } else { None });
    let scale = (dpi / 96.0).max(1.0);
    let min_w = (MIN_WIN_W_DIP * scale).round() as i32;
    let min_h = (MIN_WIN_H_DIP * scale).round() as i32;

    let (x, y, w, h) = if pinned_desktop {
        if let Some(sr) = saved_rect {
            let cw = sr.w.max(min_w).min((work.right - work.left).max(min_w));
            let ch = sr.h.max(min_h).min((work.bottom - work.top).max(min_h));
            let cx = sr.x.clamp(work.left, (work.right - cw).max(work.left));
            let cy = sr.y.clamp(work.top, (work.bottom - ch).max(work.top));
            (cx, cy, cw, ch)
        } else {
            let cw = (DEFAULT_WIN_W_DIP * scale).round() as i32;
            let ch = (DEFAULT_WIN_H_DIP * scale).round() as i32;
            let cx = work.right - cw - (28.0 * scale).round() as i32;
            let cy = work.top + (64.0 * scale).round() as i32;
            (cx, cy, cw, ch)
        }
    } else {
        let cw = (DEFAULT_WIN_W_DIP * scale).round() as i32;
        let ch = (DEFAULT_WIN_H_DIP * scale).round() as i32;
        if let Some(ap) = anchor_screen {
            let cx = (ap.x - cw / 2).clamp(work.left + 8, (work.right - cw - 8).max(work.left));
            let cy = ap.y.clamp(work.top + 8, (work.bottom - ch - 8).max(work.top));
            (cx, cy, cw, ch)
        } else {
            let cx = work.left + ((work.right - work.left) - cw) / 2;
            let cy = work.top + (48.0 * scale).round() as i32;
            (cx, cy, cw, ch)
        }
    };

    let data_box = Box::new(MemoWinData {
        core_ptr: core_cell as *const RefCell<AppCore>,
        memo_id: memo_id.clone(),
        is_zh,
        color_idx: color_idx % 4,
        pinned_desktop,
        desktop_topmost,
        dpi,
        edit_hwnd: HWND::default(),
        main_font: HFONT::default(),
        btn_font: HFONT::default(),
        bg_brush: HBRUSH::default(),
        hovered_btn: None,
        copied_flash: false,
        suppress_change: false,
        suppress_deactivate: false,
        tracking_leave: false,
    });
    let data_ptr = Box::into_raw(data_box);
    (*data_ptr).rebuild_gdi_resources();

    let topmost = !pinned_desktop || desktop_topmost;
    let ex_style = WS_EX_TOOLWINDOW | if topmost { WS_EX_TOPMOST } else { Default::default() };
    let style = WS_POPUP | WS_THICKFRAME | WS_CAPTION | WS_CLIPCHILDREN;

    let Ok(hwnd) = CreateWindowExW(
        ex_style,
        w!("ClipLineMemoWinClass"),
        w!("ClipLine Memo"),
        style,
        x,
        y,
        w,
        h,
        None,
        None,
        hinst,
        Some(data_ptr as *const std::ffi::c_void),
    ) else {
        drop(Box::from_raw(data_ptr));
        return None;
    };

    // Native Windows 11 rounded corners + shadow (harmless no-op on Windows 10)
    const DWMWA_WINDOW_CORNER_PREFERENCE_VAL: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(33);
    let round_pref: u32 = 2; // DWMWCP_ROUND
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE_VAL,
        &round_pref as *const u32 as *const std::ffi::c_void,
        std::mem::size_of::<u32>() as u32,
    );

    let crlf = normalize_crlf(&content);
    let crlf_w = to_wide_null(&crlf);
    let edit_style = WS_CHILD
        | WS_VISIBLE
        | WS_VSCROLL
        | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN | ES_NOHIDESEL) as u32);
    if let Ok(edit_hwnd) = CreateWindowExW(
        Default::default(),
        w!("EDIT"),
        PCWSTR(crlf_w.as_ptr()),
        edit_style,
        0,
        0,
        100,
        100,
        hwnd,
        HMENU(201isize as *mut _),
        hinst,
        None,
    ) {
        (*data_ptr).edit_hwnd = edit_hwnd;
        let _ = SendMessageW(
            edit_hwnd,
            WM_SETFONT,
            WPARAM((*data_ptr).main_font.0 as usize),
            LPARAM(0),
        );
        let orig_raw = SetWindowLongPtrW(edit_hwnd, GWLP_WNDPROC, edit_sub_proc as *const () as isize);
        let orig_proc: WNDPROC = if orig_raw != 0 {
            Some(std::mem::transmute::<isize, unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>(orig_raw))
        } else {
            None
        };
        let _ = EDIT_HOOKS.with(|m| {
            m.try_borrow_mut().map(|mut map| {
                map.insert(
                    edit_hwnd.0 as isize,
                    EditHookInfo {
                        orig_proc,
                        parent_hwnd: hwnd,
                    },
                );
            })
        });
    }

    let _ = SetWindowPos(
        hwnd,
        None,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE,
    );
    layout_edit_child(hwnd, &*data_ptr);

    if let Ok(mut core) = core_cell.try_borrow_mut() {
        core.memo_wins.windows.insert(memo_id.clone(), hwnd);
        if !pinned_desktop {
            core.memo_wins.popup_memo_id = Some(memo_id);
        }
    }

    if !pinned_desktop || anchor_screen.is_some() {
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(hwnd);
        if !(*data_ptr).edit_hwnd.0.is_null() {
            let _ = SetFocus((*data_ptr).edit_hwnd);
            let len_u16 = crlf.encode_utf16().count();
            let _ = SendMessageW((*data_ptr).edit_hwnd, EM_SETSEL, WPARAM(len_u16), LPARAM(len_u16 as isize));
        }
    } else {
        let _ = ShowWindow(hwnd, windows::Win32::UI::WindowsAndMessaging::SW_SHOWNOACTIVATE);
    }

    Some(hwnd)
}

pub fn open_or_focus_memo_window(
    core_cell: &RefCell<AppCore>,
    memo_id: &str,
    anchor_screen: Option<POINT>,
) {
    let (existing, old_popup, info) = {
        let Ok(core) = core_cell.try_borrow() else {
            return;
        };
        let existing = core.memo_wins.windows.get(memo_id).copied();
        let old_popup = core
            .memo_wins
            .popup_memo_id
            .as_ref()
            .filter(|id| id.as_str() != memo_id)
            .and_then(|id| core.memo_wins.windows.get(id).copied());
        let info = core
            .state
            .memos
            .iter()
            .find(|m| m.id == memo_id && !m.falling)
            .map(|m| {
                (
                    m.memo_content.clone(),
                    m.memo_color_idx,
                    m.memo_pinned,
                    m.memo_topmost,
                    m.memo_desktop_rect,
                    core.config.is_zh(),
                )
            });
        (existing, old_popup, info)
    };

    if let Some(prev_hwnd) = old_popup {
        unsafe {
            let _ = PostMessageW(prev_hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }

    if let Some(hwnd) = existing {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(hwnd);
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const MemoWinData;
            if !ptr.is_null() && !(*ptr).edit_hwnd.0.is_null() {
                let _ = SetFocus((*ptr).edit_hwnd);
            }
        }
        return;
    }

    let Some((content, color_idx, pinned, topmost, rect, is_zh)) = info else {
        return;
    };

    unsafe {
        let _ = spawn_memo_window(
            core_cell,
            SpawnMemoSpec {
                memo_id: memo_id.to_string(),
                content,
                color_idx,
                pinned_desktop: pinned,
                desktop_topmost: topmost,
                saved_rect: rect,
                is_zh,
                anchor_screen,
            },
        );
    }
}

pub fn close_memo_window(core_cell: &RefCell<AppCore>, memo_id: &str) {
    let hwnd = {
        let Ok(core) = core_cell.try_borrow() else {
            return;
        };
        core.memo_wins.windows.get(memo_id).copied()
    };
    if let Some(h) = hwnd {
        unsafe {
            let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn sync_open_memo_window(core_cell: &RefCell<AppCore>, memo_id: &str) {
    let snapshot = {
        let Ok(core) = core_cell.try_borrow() else {
            return;
        };
        let Some(hwnd) = core.memo_wins.windows.get(memo_id).copied() else {
            return;
        };
        let Some(m) = core.state.memos.iter().find(|m| m.id == memo_id && !m.falling) else {
            return;
        };
        (
            hwnd,
            m.memo_content.clone(),
            m.memo_color_idx,
            m.memo_pinned,
            m.memo_topmost,
        )
    };

    let (hwnd, content, color_idx, pinned, topmost) = snapshot;
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut MemoWinData;
        if ptr.is_null() {
            return;
        }
        let data = &mut *ptr;
        if data.color_idx != color_idx % 4 {
            data.color_idx = color_idx % 4;
            data.rebuild_gdi_resources();
        }
        data.pinned_desktop = pinned;
        data.desktop_topmost = topmost;

        let current_lf = normalize_lf(&read_window_text_utf8(data.edit_hwnd));
        if current_lf != content {
            data.suppress_change = true;
            let crlf_w = to_wide_null(&normalize_crlf(&content));
            let _ = SetWindowTextW(data.edit_hwnd, PCWSTR(crlf_w.as_ptr()));
            data.suppress_change = false;
        }
        let _ = InvalidateRect(hwnd, None, true);
    }
}

pub fn restore_pinned_desktop_memos(core_cell: &RefCell<AppCore>) {
    let to_restore = {
        let Ok(core) = core_cell.try_borrow() else {
            return;
        };
        let is_zh = core.config.is_zh();
        core.state
            .memos
            .iter()
            .filter(|m| m.memo_pinned && !m.falling)
            .map(|m| {
                (
                    m.id.clone(),
                    m.memo_content.clone(),
                    m.memo_color_idx,
                    m.memo_topmost,
                    m.memo_desktop_rect,
                    is_zh,
                )
            })
            .collect::<Vec<_>>()
    };

    for (id, content, color_idx, topmost, rect, is_zh) in to_restore {
        unsafe {
            let _ = spawn_memo_window(
                core_cell,
                SpawnMemoSpec {
                    memo_id: id,
                    content,
                    color_idx,
                    pinned_desktop: true,
                    desktop_topmost: topmost,
                    saved_rect: rect,
                    is_zh,
                    anchor_screen: None,
                },
            );
        }
    }
}
