use std::sync::atomic::{AtomicBool, Ordering};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, DeleteObject, GetMonitorInfoW, GetSysColorBrush, MonitorFromPoint, SetBkMode,
    SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, COLOR_BTNFACE, DEFAULT_CHARSET,
    DEFAULT_PITCH, FF_DONTCARE, FW_NORMAL, HDC, HFONT, HGDIOBJ, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{EM_SETLIMITTEXT, EM_SETSEL};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetCursorPos, GetDlgItem, GetMessageW, GetWindowLongPtrW, GetWindowTextLengthW,
    GetWindowTextW, IsDialogMessageW, LoadCursorW, LoadIconW, MessageBoxW, PostQuitMessage,
    RegisterClassExW, SendMessageW, SetForegroundWindow, SetWindowLongPtrW, ShowWindow,
    TranslateMessage, BN_CLICKED, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CBS_DROPDOWNLIST,
    CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CREATESTRUCTW, ES_AUTOHSCROLL, ES_NUMBER,
    GWLP_USERDATA, HMENU, IDCANCEL, IDC_ARROW, IDI_APPLICATION, IDOK, MB_ICONWARNING, MB_OK, MSG,
    SW_SHOWNORMAL, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_CREATE,
    WM_CTLCOLORSTATIC, WM_QUIT, WM_SETFONT, WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_EX_CLIENTEDGE,
    WS_EX_DLGMODALFRAME, WS_EX_TOPMOST, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

use crate::config::{MAX_AUTO_CLEAR_HOURS, MIN_AUTO_CLEAR_HOURS};

const ID_EDIT_NUM: i32 = 101;
const ID_COMBO_UNIT: i32 = 102;
const ID_STATIC_HINT: i32 = 103;

static DIALOG_OPEN: AtomicBool = AtomicBool::new(false);

struct DialogOpenGuard;

impl Drop for DialogOpenGuard {
    fn drop(&mut self) {
        DIALOG_OPEN.store(false, Ordering::Release);
    }
}

struct DialogState {
    is_zh: bool,
    initial_num: u32,
    initial_is_days: bool,
    result_hours: Option<u32>,
    done: bool,
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn initial_custom_input(current_hours: u32) -> (u32, bool) {
    if current_hours == 0 {
        (48, false)
    } else if current_hours >= 72 && current_hours.is_multiple_of(24) {
        (current_hours / 24, true)
    } else {
        (current_hours.clamp(MIN_AUTO_CLEAR_HOURS, MAX_AUTO_CLEAR_HOURS), false)
    }
}

pub fn parse_custom_auto_clear_hours(raw: &str, is_days: bool) -> Result<u32, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("empty");
    }
    let val: u32 = trimmed.parse().map_err(|_| "invalid")?;
    if val < 1 {
        return Err("range");
    }
    let total = if is_days {
        val.checked_mul(24).ok_or("range")?
    } else {
        val
    };
    if (MIN_AUTO_CLEAR_HOURS..=MAX_AUTO_CLEAR_HOURS).contains(&total) {
        Ok(total)
    } else {
        Err("range")
    }
}

unsafe fn query_cursor_monitor_and_dpi() -> (RECT, f32) {
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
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
    (work, (dpi / 96.0).max(1.0))
}

unsafe fn read_control_text(hwnd: HWND) -> String {
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len as usize) + 1];
    let copied = GetWindowTextW(hwnd, &mut buf);
    String::from_utf16_lossy(&buf[..copied as usize])
}

unsafe fn create_dialog_font(px_height: i32, face: &str) -> HFONT {
    let face_w = to_wide_null(face);
    CreateFontW(
        -px_height,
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
    )
}

unsafe extern "system" fn custom_dialog_wnd_proc(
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

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut DialogState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *ptr;

    match msg {
        WM_CTLCOLORSTATIC => {
            let ctrl = HWND(lparam.0 as *mut _);
            let hdc = HDC(wparam.0 as *mut _);
            if !ctrl.0.is_null() {
                if let Ok(hint_hwnd) = GetDlgItem(hwnd, ID_STATIC_HINT) {
                    if ctrl == hint_hwnd {
                        SetTextColor(hdc, COLORREF(0x0078_7068));
                        SetBkMode(hdc, TRANSPARENT);
                        return LRESULT(GetSysColorBrush(COLOR_BTNFACE).0 as isize);
                    }
                }
            }
            SetBkMode(hdc, TRANSPARENT);
            LRESULT(GetSysColorBrush(COLOR_BTNFACE).0 as isize)
        }

        WM_COMMAND => {
            let cmd_id = (wparam.0 & 0xFFFF) as i32;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            if code == BN_CLICKED || cmd_id == IDOK.0 || cmd_id == IDCANCEL.0 {
                if cmd_id == IDOK.0 {
                    let raw = GetDlgItem(hwnd, ID_EDIT_NUM)
                        .map(|h| read_control_text(h))
                        .unwrap_or_default();
                    let unit_idx = GetDlgItem(hwnd, ID_COMBO_UNIT)
                        .map(|h| SendMessageW(h, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0)
                        .unwrap_or(0);
                    let is_days = unit_idx == 1;

                    match parse_custom_auto_clear_hours(&raw, is_days) {
                        Ok(hours) => {
                            state.result_hours = Some(hours);
                            state.done = true;
                            let _ = DestroyWindow(hwnd);
                        }
                        Err(_) => {
                            let title = if state.is_zh { "输入有误" } else { "Invalid Duration" };
                            let body = if state.is_zh {
                                "请输入有效整数：\n• 小时范围：1 ~ 8760\n• 天数范围：1 ~ 365"
                            } else {
                                "Please enter a whole number:\n• Hours: 1 to 8760\n• Days: 1 to 365"
                            };
                            let tw = to_wide_null(title);
                            let bw = to_wide_null(body);
                            MessageBoxW(
                                hwnd,
                                PCWSTR(bw.as_ptr()),
                                PCWSTR(tw.as_ptr()),
                                MB_OK | MB_ICONWARNING,
                            );
                            if let Ok(edit_hwnd) = GetDlgItem(hwnd, ID_EDIT_NUM) {
                                let _ = SetFocus(edit_hwnd);
                                let _ = SendMessageW(
                                    edit_hwnd,
                                    EM_SETSEL,
                                    WPARAM(0),
                                    LPARAM(-1isize),
                                );
                            }
                        }
                    }
                    return LRESULT(0);
                } else if cmd_id == IDCANCEL.0 {
                    state.done = true;
                    let _ = DestroyWindow(hwnd);
                    return LRESULT(0);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }

        WM_CLOSE => {
            state.done = true;
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }

        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn prompt_custom_auto_clear_hours(current_hours: u32, is_zh: bool) -> Option<u32> {
    if DIALOG_OPEN
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return None;
    }
    let _open_guard = DialogOpenGuard;

    let (initial_num, initial_is_days) = initial_custom_input(current_hours);

    unsafe {
        let Ok(hmod) = GetModuleHandleW(None) else {
            return None;
        };
        let hinst: HINSTANCE = hmod.into();
        let class_name = w!("ClipLineCustomClearDialogClass");

        #[allow(clippy::manual_dangling_ptr)]
        const ICON_RES_ID: PCWSTR = PCWSTR(1usize as *const u16);
        let hicon = LoadIconW(hinst, ICON_RES_ID)
            .or_else(|_| LoadIconW(None, IDI_APPLICATION))
            .unwrap_or_default();

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(custom_dialog_wnd_proc),
            hInstance: hinst,
            hIcon: hicon,
            hIconSm: hicon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let (work, scale) = query_cursor_monitor_and_dpi();
        let dip = |v: f32| -> i32 { (v * scale).round() as i32 };

        let client_w = dip(344.0);
        let client_h = dip(156.0);
        let style = WS_CAPTION | WS_SYSMENU | WS_POPUP;
        let ex_style = WS_EX_TOPMOST | WS_EX_DLGMODALFRAME;

        let mut win_rect = RECT {
            left: 0,
            top: 0,
            right: client_w,
            bottom: client_h,
        };
        let _ = AdjustWindowRectEx(&mut win_rect, style, false, ex_style);
        let win_w = win_rect.right - win_rect.left;
        let win_h = win_rect.bottom - win_rect.top;
        let pos_x = work.left + ((work.right - work.left) - win_w) / 2;
        let pos_y = work.top + ((work.bottom - work.top) - win_h) / 2;

        let font_face = if is_zh { "Microsoft YaHei UI" } else { "Segoe UI" };
        let main_font = create_dialog_font(dip(15.0), font_face);
        let hint_font = create_dialog_font(dip(12.5), font_face);

        let mut state = DialogState {
            is_zh,
            initial_num,
            initial_is_days,
            result_hours: None,
            done: false,
        };

        let title_w = to_wide_null(if is_zh {
            "自定义自动清除时间"
        } else {
            "Custom Auto-Clear Duration"
        });
        let Ok(hwnd) = CreateWindowExW(
            ex_style,
            class_name,
            PCWSTR(title_w.as_ptr()),
            style,
            pos_x,
            pos_y,
            win_w,
            win_h,
            None,
            None,
            hinst,
            Some(&mut state as *mut DialogState as *const std::ffi::c_void),
        ) else {
            let _ = DeleteObject(HGDIOBJ(main_font.0));
            let _ = DeleteObject(HGDIOBJ(hint_font.0));
            return None;
        };

        let spawn_ctrl = |cls: PCWSTR,
                          text: &str,
                          st: WINDOW_STYLE,
                          ex: WINDOW_EX_STYLE,
                          x: i32,
                          y: i32,
                          w_px: i32,
                          h_px: i32,
                          id: i32,
                          font: HFONT|
         -> Option<HWND> {
            let tw = to_wide_null(text);
            let h = CreateWindowExW(
                ex,
                cls,
                PCWSTR(tw.as_ptr()),
                st,
                x,
                y,
                w_px,
                h_px,
                hwnd,
                HMENU(id as isize as *mut _),
                hinst,
                None,
            )
            .ok()?;
            let _ = SendMessageW(h, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(0));
            Some(h)
        };

        let prompt_txt = if is_zh {
            "超过以下时长未使用的截图与文本将自动清除："
        } else {
            "Auto-clear unused shots & text after:"
        };
        spawn_ctrl(
            w!("STATIC"),
            prompt_txt,
            WS_CHILD | WS_VISIBLE,
            Default::default(),
            dip(18.0),
            dip(16.0),
            dip(308.0),
            dip(22.0),
            100,
            main_font,
        );

        let initial_str = state.initial_num.to_string();
        if let Some(edit_hwnd) = spawn_ctrl(
            w!("EDIT"),
            &initial_str,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE((ES_NUMBER | ES_AUTOHSCROLL) as u32),
            WS_EX_CLIENTEDGE,
            dip(18.0),
            dip(44.0),
            dip(196.0),
            dip(28.0),
            ID_EDIT_NUM,
            main_font,
        ) {
            let _ = SendMessageW(edit_hwnd, EM_SETLIMITTEXT, WPARAM(5), LPARAM(0));
            let _ = SetFocus(edit_hwnd);
            let _ = SendMessageW(edit_hwnd, EM_SETSEL, WPARAM(0), LPARAM(-1isize));
        }

        if let Some(combo_hwnd) = spawn_ctrl(
            w!("COMBOBOX"),
            "",
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | WS_VSCROLL
                | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
            Default::default(),
            dip(224.0),
            dip(44.0),
            dip(102.0),
            dip(120.0),
            ID_COMBO_UNIT,
            main_font,
        ) {
            let opt_h = to_wide_null(if is_zh { "小时" } else { "Hours" });
            let opt_d = to_wide_null(if is_zh { "天" } else { "Days" });
            let _ = SendMessageW(
                combo_hwnd,
                CB_ADDSTRING,
                WPARAM(0),
                LPARAM(opt_h.as_ptr() as isize),
            );
            let _ = SendMessageW(
                combo_hwnd,
                CB_ADDSTRING,
                WPARAM(0),
                LPARAM(opt_d.as_ptr() as isize),
            );
            let sel = if state.initial_is_days { 1 } else { 0 };
            let _ = SendMessageW(combo_hwnd, CB_SETCURSEL, WPARAM(sel), LPARAM(0));
        }

        let hint_txt = if is_zh {
            "范围：1 ~ 8760 小时（或 1 ~ 365 天）；复制使用会自动顺延"
        } else {
            "Range: 1-8760 hours (1-365 days); copying resets timer"
        };
        spawn_ctrl(
            w!("STATIC"),
            hint_txt,
            WS_CHILD | WS_VISIBLE,
            Default::default(),
            dip(18.0),
            dip(80.0),
            dip(308.0),
            dip(20.0),
            ID_STATIC_HINT,
            hint_font,
        );

        spawn_ctrl(
            w!("BUTTON"),
            if is_zh { "确定" } else { "OK" },
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32),
            Default::default(),
            dip(158.0),
            dip(112.0),
            dip(80.0),
            dip(28.0),
            IDOK.0,
            main_font,
        );
        spawn_ctrl(
            w!("BUTTON"),
            if is_zh { "取消" } else { "Cancel" },
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
            Default::default(),
            dip(246.0),
            dip(112.0),
            dip(80.0),
            dip(28.0),
            IDCANCEL.0,
            main_font,
        );

        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(hwnd);

        let mut msg = MSG::default();
        while !state.done && GetMessageW(&mut msg, None, 0, 0).into() {
            if msg.message == WM_QUIT {
                PostQuitMessage(msg.wParam.0 as i32);
                break;
            }
            if !IsDialogMessageW(hwnd, &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        if !state.done {
            let _ = DestroyWindow(hwnd);
        }
        let _ = DeleteObject(HGDIOBJ(main_font.0));
        let _ = DeleteObject(HGDIOBJ(hint_font.0));
        state.result_hours
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_duration_input_defaults_and_parsing() {
        assert_eq!(initial_custom_input(0), (48, false));
        assert_eq!(initial_custom_input(24), (24, false));
        assert_eq!(initial_custom_input(48), (48, false));
        assert_eq!(initial_custom_input(72), (3, true));
        assert_eq!(initial_custom_input(168), (7, true));
        assert_eq!(initial_custom_input(12), (12, false));

        assert_eq!(parse_custom_auto_clear_hours("1", false), Ok(1));
        assert_eq!(parse_custom_auto_clear_hours(" 48 ", false), Ok(48));
        assert_eq!(parse_custom_auto_clear_hours("8760", false), Ok(8760));
        assert_eq!(parse_custom_auto_clear_hours("3", true), Ok(72));
        assert_eq!(parse_custom_auto_clear_hours("365", true), Ok(8760));

        assert!(parse_custom_auto_clear_hours("", false).is_err());
        assert!(parse_custom_auto_clear_hours("0", false).is_err());
        assert!(parse_custom_auto_clear_hours("0", true).is_err());
        assert!(parse_custom_auto_clear_hours("8761", false).is_err());
        assert!(parse_custom_auto_clear_hours("366", true).is_err());
        assert!(parse_custom_auto_clear_hours("abc", false).is_err());
    }
}
