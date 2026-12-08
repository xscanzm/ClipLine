use std::cell::RefCell;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, ScreenToClient, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, RegisterHotKey, TrackMouseEvent, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_CONTROL,
    TME_LEAVE, TRACKMOUSEEVENT, VK_CONTROL, VK_ESCAPE, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, GetCursorPos,
    GetWindowLongPtrW, KillTimer, LoadCursorW, MessageBoxW, PostMessageW, RegisterClassExW,
    SetCursor, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TrackPopupMenuEx, CS_DBLCLKS, GWLP_USERDATA, HTCLIENT, HTTRANSPARENT, HWND_TOPMOST, IDC_ARROW,
    IDC_HAND, IDYES, MA_NOACTIVATE, MB_DEFBUTTON2, MB_ICONQUESTION, MB_YESNO, MF_CHECKED,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    WM_CREATE, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEHWHEEL,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST, WM_NULL, WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const WM_MOUSELEAVE: u32 = 0x02A3;

use crate::app::{AppCore, HOTKEY_COPY_SEL, HOTKEY_ESC_SEL};
use crate::drag_drop;
use crate::imaging;
use crate::layout::{
    compute_card_layouts, get_scroll_bounds, hit_test, sync_card_anchors, HitPart, Pt, PANEL_HEIGHT,
};
use crate::memo::memo_color_name;
use crate::memo_win;
use crate::model::{now_unix_secs, rand_range_f32};
use crate::shell_ops;
use crate::sound;

pub const ID_TIMER_ANIM: usize = 1;
pub const ID_TIMER_HOVER: usize = 2;
pub const ID_TIMER_GUST: usize = 3;
pub const ID_TIMER_LONG_PRESS: usize = 4;
pub const ID_TIMER_STARTUP_PEEK: usize = 5;

const SLIDE_DURATION_SECS: f32 = 0.24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlideMode {
    Idle,
    SlidingIn,
    SlidingOut,
}

pub struct PanelState {
    pub hwnd: HWND,
    pub monitor_rect: RECT,
    pub dpi: f32,
    pub width_dip: f32,

    pub is_revealed: bool,
    pub pinned: bool,
    pub peek_until: Option<Instant>,
    pub hot_zone_since: Option<Instant>,
    pub away_since: Option<Instant>,
    pub hover_interval_ms: u32,
    pub last_cursor_pos: Option<(i32, i32)>,

    pub offset_y: f32,
    pub slide_mode: SlideMode,
    pub slide_start_offset: f32,
    pub slide_target_offset: f32,
    pub slide_start_time: Instant,

    pub scroll_x: f32,
    pub target_scroll_x: f32,

    pub anim_running: bool,
    pub last_tick_time: Instant,
    pub gust_scheduled: bool,
    pub menu_open: bool,
    pub sel_hotkeys_registered: bool,

    pub hovered_item_id: Option<String>,
    pub hovered_part: Option<HitPart>,
    pub press_down_pos: Option<Pt>,
    pub press_item_id: Option<String>,
    pub press_row_idx: Option<usize>,
    pub did_long_press: bool,
    pub tracking_leave: bool,
}

impl PanelState {
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            hwnd: HWND::default(),
            monitor_rect: RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            dpi: 96.0,
            width_dip: 1920.0,
            is_revealed: false,
            pinned: false,
            peek_until: None,
            hot_zone_since: None,
            away_since: None,
            hover_interval_ms: 0,
            last_cursor_pos: None,
            offset_y: -PANEL_HEIGHT,
            slide_mode: SlideMode::Idle,
            slide_start_offset: -PANEL_HEIGHT,
            slide_target_offset: -PANEL_HEIGHT,
            slide_start_time: now,
            scroll_x: 0.0,
            target_scroll_x: 0.0,
            anim_running: false,
            last_tick_time: now,
            gust_scheduled: false,
            menu_open: false,
            sel_hotkeys_registered: false,
            hovered_item_id: None,
            hovered_part: None,
            press_down_pos: None,
            press_item_id: None,
            press_row_idx: None,
            did_long_press: false,
            tracking_leave: false,
        }
    }

    pub fn dpi_scale(&self) -> f32 {
        (self.dpi / 96.0).max(1.0)
    }

    pub fn window_pixel_size(&self) -> (i32, i32) {
        let w = (self.monitor_rect.right - self.monitor_rect.left).max(1);
        let h = (PANEL_HEIGHT * self.dpi_scale()).round() as i32;
        (w, h.max(1))
    }

    pub fn window_pixel_pos(&self) -> (i32, i32) {
        let x = self.monitor_rect.left;
        let y = self.monitor_rect.top + (self.offset_y * self.dpi_scale()).round() as i32;
        (x, y)
    }

    pub fn place_on_monitor(&mut self, cursor: POINT) {
        unsafe {
            let hmon = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                self.monitor_rect = mi.rcMonitor;
            }
            let mut dpi_x = 96u32;
            let mut dpi_y = 96u32;
            if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok()
                && dpi_x >= 96
            {
                self.dpi = dpi_x as f32;
            } else {
                self.dpi = 96.0;
            }
            let px_w = (self.monitor_rect.right - self.monitor_rect.left).max(1) as f32;
            self.width_dip = px_w / self.dpi_scale();
        }
    }
}

pub fn register_and_create_panel(core_ptr: *const RefCell<AppCore>) -> windows::core::Result<HWND> {
    unsafe {
        let hinst = GetModuleHandleW(None)?;
        let class_name = w!("ClipLinePanelClass");

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(panel_wnd_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
            class_name,
            w!("ClipLinePanel"),
            WS_POPUP,
            0,
            -(PANEL_HEIGHT as i32),
            1920,
            PANEL_HEIGHT as i32,
            None,
            None,
            hinst,
            Some(core_ptr as *const std::ffi::c_void),
        )?;
        Ok(hwnd)
    }
}

pub fn set_hover_timer_interval(panel: &mut PanelState, interval_ms: u32) {
    if panel.hover_interval_ms == interval_ms || panel.hwnd.0.is_null() {
        return;
    }
    panel.hover_interval_ms = interval_ms;
    unsafe {
        SetTimer(panel.hwnd, ID_TIMER_HOVER, interval_ms, None);
    }
}

pub fn ensure_anim_running(panel: &mut PanelState) {
    if !panel.anim_running && !panel.hwnd.0.is_null() {
        panel.anim_running = true;
        panel.last_tick_time = Instant::now();
        unsafe {
            SetTimer(panel.hwnd, ID_TIMER_ANIM, 16, None);
        }
    }
}

pub fn stop_anim_timer(panel: &mut PanelState) {
    if panel.anim_running && !panel.hwnd.0.is_null() {
        panel.anim_running = false;
        unsafe {
            let _ = KillTimer(panel.hwnd, ID_TIMER_ANIM);
        }
    }
}

pub fn schedule_gust_if_revealed(panel: &mut PanelState) {
    if panel.is_revealed && !panel.gust_scheduled && !panel.hwnd.0.is_null() {
        let ms = rand_range_f32(7000.0, 16000.0) as u32;
        panel.gust_scheduled = true;
        unsafe {
            SetTimer(panel.hwnd, ID_TIMER_GUST, ms, None);
        }
    }
}

pub fn stop_gust_timer(panel: &mut PanelState) {
    if panel.gust_scheduled && !panel.hwnd.0.is_null() {
        panel.gust_scheduled = false;
        unsafe {
            let _ = KillTimer(panel.hwnd, ID_TIMER_GUST);
        }
    }
}

pub fn sync_selection_hotkeys(core: &mut AppCore) {
    let should_reg = core.panel.is_revealed
        && core.state.has_any_selection()
        && !core.memo_wins.any_focused();
    if should_reg == core.panel.sel_hotkeys_registered {
        return;
    }
    unsafe {
        if should_reg {
            let _ = RegisterHotKey(core.msg_hwnd, HOTKEY_COPY_SEL, MOD_CONTROL, 0x43); // Ctrl+C
            let _ = RegisterHotKey(core.msg_hwnd, HOTKEY_ESC_SEL, HOT_KEY_MODIFIERS(0), VK_ESCAPE.0 as u32);
            core.panel.sel_hotkeys_registered = true;
        } else {
            let _ = UnregisterHotKey(core.msg_hwnd, HOTKEY_COPY_SEL);
            let _ = UnregisterHotKey(core.msg_hwnd, HOTKEY_ESC_SEL);
            core.panel.sel_hotkeys_registered = false;
        }
    }
}

pub fn render_and_present(core: &mut AppCore) {
    let (w_px, h_px) = core.panel.window_pixel_size();
    let dpi = core.panel.dpi;
    if core.renderer.ensure_surface(w_px, h_px, dpi).is_ok() {
        let now = now_unix_secs();
        let is_zh = core.config.is_zh();
        let _ = core.renderer.render(
            &core.state,
            core.panel.scroll_x,
            is_zh,
            core.panel.hovered_item_id.as_deref(),
            core.panel.hovered_part,
            now,
        );
        let (x, y) = core.panel.window_pixel_pos();
        core.renderer.present_layered(core.panel.hwnd, x, y);
    }
}

pub fn reveal_panel(core: &mut AppCore, pinned: bool, peek_seconds: f32) {
    crate::toast::dismiss_toast(core);
    if core.purge_expired_history() {
        clamp_panel_scroll(core);
    }
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    core.panel.place_on_monitor(pt);
    if pinned {
        core.panel.pinned = true;
    }
    if peek_seconds > 0.0 {
        let until = Instant::now() + Duration::from_secs_f32(peek_seconds);
        core.panel.peek_until = Some(match core.panel.peek_until {
            Some(prev) if prev > until => prev,
            _ => until,
        });
    }
    core.panel.away_since = None;
    core.panel.is_revealed = true;

    render_and_present(core);

    unsafe {
        let _ = ShowWindow(core.panel.hwnd, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(
            core.panel.hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }

    core.panel.slide_mode = SlideMode::SlidingIn;
    core.panel.slide_start_offset = core.panel.offset_y;
    core.panel.slide_target_offset = 0.0;
    core.panel.slide_start_time = Instant::now();

    ensure_anim_running(&mut core.panel);
    set_hover_timer_interval(&mut core.panel, 33);
    schedule_gust_if_revealed(&mut core.panel);
    sync_selection_hotkeys(core);
}

pub fn retract_panel(core: &mut AppCore) {
    if !core.panel.is_revealed && core.panel.slide_mode != SlideMode::SlidingIn {
        return;
    }
    core.panel.is_revealed = false;
    core.panel.pinned = false;
    core.panel.peek_until = None;
    core.panel.away_since = None;
    stop_gust_timer(&mut core.panel);
    sync_selection_hotkeys(core);

    core.panel.slide_mode = SlideMode::SlidingOut;
    core.panel.slide_start_offset = core.panel.offset_y;
    core.panel.slide_target_offset = -PANEL_HEIGHT;
    core.panel.slide_start_time = Instant::now();
    ensure_anim_running(&mut core.panel);
}

pub fn toggle_panel(core: &mut AppCore) {
    if core.panel.is_revealed {
        retract_panel(core);
    } else {
        reveal_panel(core, true, 0.0);
    }
}

pub fn clamp_panel_scroll(core: &mut AppCore) {
    let cards = core.state.visible_cards();
    let (min_s, max_s) = get_scroll_bounds(&cards, core.panel.width_dip);
    core.panel.target_scroll_x = core.panel.target_scroll_x.clamp(min_s, max_s);
}

fn on_anim_tick(core: &mut AppCore) {
    let now_inst = Instant::now();
    let dt = (now_inst - core.panel.last_tick_time)
        .as_secs_f32()
        .clamp(0.001, 0.05);
    core.panel.last_tick_time = now_inst;
    let now = now_unix_secs();

    let mut need_repaint = false;
    let mut moved_only = false;

    // 1. Slide animation
    if core.panel.slide_mode != SlideMode::Idle {
        let elapsed = (now_inst - core.panel.slide_start_time).as_secs_f32();
        let t = (elapsed / SLIDE_DURATION_SECS).clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - t).powi(3); // OutCubic
        core.panel.offset_y = core.panel.slide_start_offset
            + (core.panel.slide_target_offset - core.panel.slide_start_offset) * eased;
        moved_only = true;

        if t >= 1.0 {
            let mode = core.panel.slide_mode;
            core.panel.slide_mode = SlideMode::Idle;
            if mode == SlideMode::SlidingOut {
                unsafe {
                    let _ = ShowWindow(core.panel.hwnd, SW_HIDE);
                }
                core.renderer.release_surface();
                stop_anim_timer(&mut core.panel);
                set_hover_timer_interval(&mut core.panel, 250);
                return;
            }
        }
    }

    // 2. Sync anchors before physics/falling so dropping cards stay anchored
    sync_card_anchors(&mut core.state, core.panel.width_dip, core.panel.scroll_x);

    // 3. Card physics & falling cleanup
    if core.state.update_physics(dt, now) {
        need_repaint = true;
    }

    // 4. Horizontal scroll smoothing
    let diff = core.panel.target_scroll_x - core.panel.scroll_x;
    if diff.abs() > 0.4 {
        core.panel.scroll_x += diff * 0.22;
        need_repaint = true;
    } else {
        core.panel.scroll_x = core.panel.target_scroll_x;
    }

    if need_repaint {
        render_and_present(core);
    } else if moved_only {
        let (x, y) = core.panel.window_pixel_pos();
        if core.renderer.has_surface() {
            core.renderer.move_layered(core.panel.hwnd, x, y);
        } else {
            unsafe {
                let _ = SetWindowPos(
                    core.panel.hwnd,
                    HWND_TOPMOST,
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
        }
    }

    if !need_repaint && core.panel.slide_mode == SlideMode::Idle {
        stop_anim_timer(&mut core.panel);
    }
}

fn on_hover_tick(core: &mut AppCore) {
    let now_inst = Instant::now();
    let mut pos = POINT::default();
    unsafe {
        if GetCursorPos(&mut pos).is_err() {
            return;
        }
    }

    if !core.panel.is_revealed {
        let cursor_moved = core.panel.last_cursor_pos != Some((pos.x, pos.y));
        core.panel.last_cursor_pos = Some((pos.x, pos.y));

        if !cursor_moved && core.panel.hot_zone_since.is_none() {
            set_hover_timer_interval(&mut core.panel, 250);
            return;
        }

        core.panel.place_on_monitor(pos);
        let mon = core.panel.monitor_rect;
        let dist_from_top = (pos.y - mon.top).max(0);
        let top_band = (5.0 * core.panel.dpi_scale()).round() as i32;
        let in_top_band = pos.x >= mon.left
            && pos.x <= mon.right
            && pos.y >= mon.top
            && pos.y <= mon.top + top_band;

        if in_top_band {
            set_hover_timer_interval(&mut core.panel, 45);
            let since = *core.panel.hot_zone_since.get_or_insert(now_inst);
            if now_inst.duration_since(since).as_secs_f32() >= 0.25 {
                core.panel.hot_zone_since = None;
                if !shell_ops::is_fullscreen_active(core.panel.hwnd, mon) {
                    reveal_panel(core, false, 0.0);
                }
            }
        } else {
            core.panel.hot_zone_since = None;
            if !cursor_moved || dist_from_top > 120 {
                set_hover_timer_interval(&mut core.panel, 250);
            } else {
                set_hover_timer_interval(&mut core.panel, 75);
            }
        }
    } else {
        set_hover_timer_interval(&mut core.panel, 33);
        let mon = core.panel.monitor_rect;
        let zone_h = ((PANEL_HEIGHT + 14.0) * core.panel.dpi_scale()).round() as i32;
        let inside = pos.x >= mon.left
            && pos.x <= mon.right
            && pos.y >= mon.top
            && pos.y <= mon.top + zone_h;

        if inside && core.panel.pinned {
            core.panel.pinned = false;
        }

        let in_peek = core
            .panel
            .peek_until
            .map(|u| now_inst < u)
            .unwrap_or(false);
        let busy = core.panel.pinned
            || core.state.dragging_id.is_some()
            || in_peek
            || core.panel.menu_open
            || core.memo_wins.has_popup_open();

        if inside || busy {
            core.panel.away_since = None;
        } else {
            let since = *core.panel.away_since.get_or_insert(now_inst);
            if now_inst.duration_since(since).as_secs_f32() >= 0.45 {
                core.panel.away_since = None;
                retract_panel(core);
            }
        }
    }
}

fn on_gust_tick(core: &mut AppCore) {
    core.panel.gust_scheduled = false;
    if core.panel.is_revealed && core.state.dragging_id.is_none() && core.state.live_count() > 0 {
        let strength = rand_range_f32(1.8, 3.4);
        for card in core.state.visible_cards_mut() {
            if !card.falling {
                let jitter = rand_range_f32(-0.35, 0.35);
                card.nudge(strength + jitter);
            }
        }
        ensure_anim_running(&mut core.panel);
    }
    schedule_gust_if_revealed(&mut core.panel);
}

#[inline]
fn lparam_to_dip(lparam: LPARAM, scale: f32) -> Pt {
    let x = (lparam.0 & 0xFFFF) as i16 as f32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
    Pt::new(x / scale, y / scale)
}

#[inline]
fn is_ctrl_down() -> bool {
    unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 }
}

#[inline]
fn is_shift_down() -> bool {
    unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 }
}

fn hit_test_in_panel(core: &AppCore, dip_pt: Pt) -> Option<crate::layout::HitResult> {
    let cards = core.state.visible_cards();
    let layouts = compute_card_layouts(&cards, core.panel.width_dip, core.panel.scroll_x);
    let sel_shots = core.state.get_selected_screenshot_count();
    hit_test(dip_pt, &cards, &layouts, core.panel.width_dip, sel_shots)
}

fn clear_hover_states(core: &mut AppCore) -> bool {
    let mut changed = false;
    for c in core.state.visible_cards_mut() {
        if c.hovered
            || c.hovered_row_idx.is_some()
            || c.hovered_del_row.is_some()
            || c.hovered_memo_check_line.is_some()
        {
            c.hovered = false;
            c.hovered_row_idx = None;
            c.hovered_del_row = None;
            c.hovered_memo_check_line = None;
            changed = true;
        }
    }
    if core.panel.hovered_item_id.is_some() || core.panel.hovered_part.is_some() {
        core.panel.hovered_item_id = None;
        core.panel.hovered_part = None;
        changed = true;
    }
    changed
}

fn handle_mouse_move(core_cell: &RefCell<AppCore>, hwnd: HWND, lparam: LPARAM) {
    let drag_payload: Option<(String, Option<usize>)>;
    {
        let Ok(mut core) = core_cell.try_borrow_mut() else {
            return;
        };
        if !core.panel.tracking_leave {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            core.panel.tracking_leave = true;
        }

        let dip_pt = lparam_to_dip(lparam, core.panel.dpi_scale());
        let hit = hit_test_in_panel(&core, dip_pt);
        let hit_id = hit.as_ref().and_then(|h| h.card_id.clone());
        let hit_part = hit.as_ref().map(|h| h.part);
        let hit_row = hit.as_ref().and_then(|h| h.row_idx);
        let hit_del = hit.as_ref().map(|h| h.is_row_del).unwrap_or(false);

        let mut changed = false;
        for c in core.state.visible_cards_mut() {
            let should_hover = hit_id.as_deref() == Some(c.id.as_str());
            if c.hovered != should_hover {
                c.hovered = should_hover;
                changed = true;
            }
            if c.is_note() {
                let hov_row = if should_hover { hit_row } else { None };
                let hov_del = if should_hover && hit_del { hit_row } else { None };
                if c.hovered_row_idx != hov_row || c.hovered_del_row != hov_del {
                    c.hovered_row_idx = hov_row;
                    c.hovered_del_row = hov_del;
                    changed = true;
                }
            } else if c.is_memo() {
                let hov_chk = if should_hover && hit_part == Some(HitPart::MemoCheckbox) {
                    hit_row
                } else {
                    None
                };
                if c.hovered_memo_check_line != hov_chk {
                    c.hovered_memo_check_line = hov_chk;
                    changed = true;
                }
            }
        }
        if core.panel.hovered_item_id != hit_id || core.panel.hovered_part != hit_part {
            core.panel.hovered_item_id = hit_id;
            core.panel.hovered_part = hit_part;
            changed = true;
        }

        drag_payload = if let (Some(down), Some(pid), false) = (
            core.panel.press_down_pos,
            core.panel.press_item_id.clone(),
            core.panel.did_long_press,
        ) {
            let dist = (dip_pt.x - down.x).hypot(dip_pt.y - down.y);
            if dist > 6.0 {
                unsafe {
                    let _ = KillTimer(hwnd, ID_TIMER_LONG_PRESS);
                }
                let r_idx = core.panel.press_row_idx;
                core.panel.press_down_pos = None;
                core.panel.press_item_id = None;
                core.panel.press_row_idx = None;
                if let Some(c) = core.state.find_card_mut(&pid) {
                    c.pressed = false;
                    c.dragging = true;
                }
                core.state.dragging_id = Some(pid.clone());
                changed = true;
                Some((pid, r_idx))
            } else {
                None
            }
        } else {
            None
        };

        if changed {
            render_and_present(&mut core);
        }
    }

    if let Some((item_id, row_idx)) = drag_payload {
        enum DragData {
            Text { snip_id: Option<String>, text: String },
            File(std::path::PathBuf),
            None,
        }
        let data = {
            let Ok(core) = core_cell.try_borrow() else {
                return;
            };
            match core.state.find_card(&item_id) {
                Some(c) if c.is_note() => {
                    let snip = row_idx
                        .and_then(|ri| c.snippets.get(ri))
                        .or_else(|| c.snippets.first());
                    let txt = snip.map(|s| s.text.clone()).unwrap_or_default();
                    let sid = snip.map(|s| s.id.clone());
                    if txt.is_empty() {
                        DragData::None
                    } else {
                        DragData::Text {
                            snip_id: sid,
                            text: txt,
                        }
                    }
                }
                Some(c) if c.is_memo() => {
                    if c.memo_content.trim().is_empty() {
                        DragData::None
                    } else {
                        DragData::Text {
                            snip_id: None,
                            text: c.memo_content.clone(),
                        }
                    }
                }
                Some(c) => match &c.path {
                    Some(p) if p.exists() => DragData::File(p.clone()),
                    _ => DragData::None,
                },
                None => DragData::None,
            }
        };

        let (dropped, dropped_snip_id, is_shot_drop) = match data {
            DragData::Text { snip_id, text } => (drag_drop::start_text_drag(&text), snip_id, false),
            DragData::File(p) => {
                let dib = imaging::image_file_to_dib_bytes(&p);
                (drag_drop::start_file_drag(p, dib), None, true)
            }
            DragData::None => (false, None, false),
        };

        let Ok(mut core) = core_cell.try_borrow_mut() else {
            return;
        };
        if let Some(c) = core.state.find_card_mut(&item_id) {
            c.dragging = false;
        }
        core.state.dragging_id = None;
        let mut need_save = core.state.prune_missing_screenshots();
        if dropped {
            let now = now_unix_secs();
            if is_shot_drop && core.state.touch_screenshot(&item_id, now) {
                need_save = true;
            } else if let Some(sid) = dropped_snip_id {
                if core.state.touch_snippet(&sid, now) {
                    need_save = true;
                }
            }
        }
        if need_save {
            core.save_state();
        }
        render_and_present(&mut core);
        ensure_anim_running(&mut core.panel);
    }
}

fn memo_card_popup_anchor(core: &AppCore, memo_id: &str) -> Option<POINT> {
    let cards = core.state.visible_cards();
    let layouts = compute_card_layouts(&cards, core.panel.width_dip, core.panel.scroll_x);
    let idx = cards.iter().position(|c| c.id == memo_id)?;
    let lay = layouts.get(idx)?;
    let (wx, wy) = core.panel.window_pixel_pos();
    let scale = core.panel.dpi_scale();
    Some(POINT {
        x: wx + (lay.card_rect.center_x() * scale).round() as i32,
        y: wy + ((lay.card_rect.top + 8.0) * scale).round() as i32,
    })
}

enum LeftDownDeferred {
    OpenMemo { memo_id: String, anchor: Option<POINT> },
    SyncMemo(String),
    ToggleMemoPin { memo_id: String, pinned: bool, anchor: Option<POINT> },
    ConfirmDeleteMemo { memo_id: String },
}

fn handle_left_down(core_cell: &RefCell<AppCore>, hwnd: HWND, lparam: LPARAM) {
    let deferred: Option<LeftDownDeferred> = {
        let Ok(mut core) = core_cell.try_borrow_mut() else {
            return;
        };
        let dip_pt = lparam_to_dip(lparam, core.panel.dpi_scale());
        let is_ctrl = is_ctrl_down();
        let is_shift = is_shift_down();

        let Some(hit) = hit_test_in_panel(&core, dip_pt) else {
            return;
        };

        let mut out_deferred = None;
        match hit.part {
            HitPart::NewMemoBtn => {
                let color_idx = (core.state.memos.len() % 4) as u8;
                let memo_id = core.state.add_memo(String::new(), color_idx);
                core.save_notes();
                core.panel.target_scroll_x = 0.0;
                core.panel.scroll_x = 0.0;
                render_and_present(&mut core);
                ensure_anim_running(&mut core.panel);
                let anchor = memo_card_popup_anchor(&core, &memo_id);
                out_deferred = Some(LeftDownDeferred::OpenMemo { memo_id, anchor });
            }
            HitPart::MemoCheckbox => {
                if let (Some(cid), Some(line_idx)) = (hit.card_id, hit.row_idx) {
                    if core.state.toggle_memo_checklist_line(&cid, line_idx).is_some() {
                        sound::play_tink(core.config.data.sound_on);
                        core.save_notes();
                        render_and_present(&mut core);
                        ensure_anim_running(&mut core.panel);
                        out_deferred = Some(LeftDownDeferred::SyncMemo(cid));
                    }
                }
            }
            HitPart::MemoBtnPin => {
                if let Some(cid) = hit.card_id {
                    let curr = core
                        .state
                        .memos
                        .iter()
                        .find(|m| m.id == cid && !m.falling)
                        .map(|m| m.memo_pinned)
                        .unwrap_or(false);
                    let next = !curr;
                    if core.state.set_memo_pinned(&cid, next) {
                        core.save_notes();
                        if next {
                            sound::play_tink(core.config.data.sound_on);
                        } else {
                            sound::play_pop(core.config.data.sound_on);
                        }
                        render_and_present(&mut core);
                        ensure_anim_running(&mut core.panel);
                        let anchor = memo_card_popup_anchor(&core, &cid);
                        out_deferred = Some(LeftDownDeferred::ToggleMemoPin {
                            memo_id: cid,
                            pinned: next,
                            anchor,
                        });
                    }
                }
            }
            HitPart::MemoBtnCopy => {
                if let Some(cid) = hit.card_id {
                    core.copy_memo(&cid);
                    render_and_present(&mut core);
                    ensure_anim_running(&mut core.panel);
                }
            }
            HitPart::ShotCapsuleCopy => {
                core.copy_selected_screenshots();
                render_and_present(&mut core);
                ensure_anim_running(&mut core.panel);
                sync_selection_hotkeys(&mut core);
            }
            HitPart::ShotCapsuleStitch => {
                core.request_stitch_selected();
                render_and_present(&mut core);
                ensure_anim_running(&mut core.panel);
                sync_selection_hotkeys(&mut core);
            }
            HitPart::ShotCapsuleClose => {
                core.state.clear_all_selections();
                render_and_present(&mut core);
                sync_selection_hotkeys(&mut core);
            }
            HitPart::NoteCapsuleCopy => {
                if let Some(cid) = hit.card_id {
                    core.copy_selected_snippets(&cid);
                    render_and_present(&mut core);
                    ensure_anim_running(&mut core.panel);
                    sync_selection_hotkeys(&mut core);
                }
            }
            HitPart::NoteCapsuleClose => {
                if let Some(cid) = hit.card_id {
                    if let Some(c) = core.state.find_card_mut(&cid) {
                        c.clear_snippet_selection();
                    }
                    render_and_present(&mut core);
                    sync_selection_hotkeys(&mut core);
                }
            }
            HitPart::NoteBtnSelect => {
                if let Some(cid) = hit.card_id {
                    if let Some(c) = core.state.find_card_mut(&cid) {
                        c.multi_select_mode = true;
                    }
                    render_and_present(&mut core);
                }
            }
            HitPart::NoteBtnAll => {
                if let Some(cid) = hit.card_id {
                    if let Some(c) = core.state.find_card_mut(&cid) {
                        c.select_all_snippets();
                    }
                    render_and_present(&mut core);
                    sync_selection_hotkeys(&mut core);
                }
            }
            HitPart::NoteBtnExit => {
                if let Some(cid) = hit.card_id {
                    if let Some(c) = core.state.find_card_mut(&cid) {
                        c.clear_snippet_selection();
                    }
                    render_and_present(&mut core);
                    sync_selection_hotkeys(&mut core);
                }
            }
            HitPart::Cross => {
                if let Some(cid) = hit.card_id {
                    let memo_empty = core
                        .state
                        .find_card(&cid)
                        .filter(|c| c.is_memo())
                        .map(|c| c.memo_content.trim().is_empty());
                    if let Some(is_empty) = memo_empty {
                        if is_empty {
                            core.discard_card(&cid, false);
                            clamp_panel_scroll(&mut core);
                            render_and_present(&mut core);
                            ensure_anim_running(&mut core.panel);
                        } else {
                            out_deferred = Some(LeftDownDeferred::ConfirmDeleteMemo { memo_id: cid });
                        }
                    } else {
                        core.discard_card(&cid, false);
                        clamp_panel_scroll(&mut core);
                        render_and_present(&mut core);
                        ensure_anim_running(&mut core.panel);
                        sync_selection_hotkeys(&mut core);
                    }
                }
            }
            HitPart::ShotCheck => {
                if let Some(cid) = hit.card_id {
                    if let Some(c) = core.state.find_card_mut(&cid) {
                        c.selected = !c.selected;
                    }
                    render_and_present(&mut core);
                    sync_selection_hotkeys(&mut core);
                }
            }
            HitPart::Card => {
                let Some(cid) = hit.card_id else {
                    return;
                };
                let card_kind = core
                    .state
                    .find_card(&cid)
                    .map(|c| (c.is_memo(), c.is_note()));

                match card_kind {
                    Some((true, _)) => {
                        core.panel.press_down_pos = Some(dip_pt);
                        core.panel.press_item_id = Some(cid.clone());
                        core.panel.press_row_idx = None;
                        core.panel.did_long_press = false;
                        if let Some(c) = core.state.find_card_mut(&cid) {
                            c.pressed = true;
                            c.press_start_time = now_unix_secs();
                        }
                        ensure_anim_running(&mut core.panel);
                    }
                    Some((_, true)) => {
                        if let Some(row_idx) = hit.row_idx {
                            if hit.is_row_del {
                                let snip_id = core
                                    .state
                                    .find_card(&cid)
                                    .and_then(|c| c.snippets.get(row_idx))
                                    .map(|s| s.id.clone());
                                if let Some(sid) = snip_id {
                                    core.remove_snippet(&sid);
                                    clamp_panel_scroll(&mut core);
                                    render_and_present(&mut core);
                                    sync_selection_hotkeys(&mut core);
                                }
                                return;
                            }

                            if is_ctrl || core.state.find_card(&cid).map(|c| c.multi_select_mode).unwrap_or(false) {
                                if let Some(c) = core.state.find_card_mut(&cid) {
                                    if let Some(sid) = c.snippets.get(row_idx).map(|s| s.id.clone()) {
                                        c.toggle_select_snippet(&sid);
                                        c.last_selected_row_idx = Some(row_idx);
                                    }
                                }
                                render_and_present(&mut core);
                                sync_selection_hotkeys(&mut core);
                                return;
                            }

                            if is_shift {
                                if let Some(c) = core.state.find_card_mut(&cid) {
                                    if let Some(prev) = c.last_selected_row_idx {
                                        c.select_range_snippets(prev, row_idx);
                                    } else if let Some(sid) = c.snippets.get(row_idx).map(|s| s.id.clone()) {
                                        c.toggle_select_snippet(&sid);
                                    }
                                    c.last_selected_row_idx = Some(row_idx);
                                }
                                render_and_present(&mut core);
                                sync_selection_hotkeys(&mut core);
                                return;
                            }

                            core.panel.press_down_pos = Some(dip_pt);
                            core.panel.press_item_id = Some(cid.clone());
                            core.panel.press_row_idx = Some(row_idx);
                            core.panel.did_long_press = false;
                            if let Some(c) = core.state.find_card_mut(&cid) {
                                c.pressed = true;
                                c.press_start_time = now_unix_secs();
                            }
                            ensure_anim_running(&mut core.panel);
                        }
                    }
                    Some((false, false)) => {
                        if is_ctrl {
                            if let Some(c) = core.state.find_card_mut(&cid) {
                                c.selected = !c.selected;
                            }
                            render_and_present(&mut core);
                            sync_selection_hotkeys(&mut core);
                            return;
                        }
                        if is_shift {
                            let shots = &mut core.state.screenshots;
                            if let Some(curr_idx) = shots.iter().position(|s| s.id == cid) {
                                let start_i = shots.iter().rposition(|s| s.selected).unwrap_or(0);
                                let low = start_i.min(curr_idx);
                                let high = start_i.max(curr_idx);
                                for s in shots.iter_mut().take(high + 1).skip(low) {
                                    if !s.falling {
                                        s.selected = true;
                                    }
                                }
                            }
                            render_and_present(&mut core);
                            sync_selection_hotkeys(&mut core);
                            return;
                        }

                        core.panel.press_down_pos = Some(dip_pt);
                        core.panel.press_item_id = Some(cid.clone());
                        core.panel.press_row_idx = None;
                        core.panel.did_long_press = false;
                        if let Some(c) = core.state.find_card_mut(&cid) {
                            c.pressed = true;
                            c.press_start_time = now_unix_secs();
                        }
                        unsafe {
                            SetTimer(hwnd, ID_TIMER_LONG_PRESS, 450, None);
                        }
                        ensure_anim_running(&mut core.panel);
                    }
                    None => {}
                }
            }
            _ => {}
        }
        out_deferred
    };

    if let Some(act) = deferred {
        match act {
            LeftDownDeferred::OpenMemo { memo_id, anchor } => {
                memo_win::open_or_focus_memo_window(core_cell, &memo_id, anchor);
            }
            LeftDownDeferred::SyncMemo(memo_id) => {
                memo_win::sync_open_memo_window(core_cell, &memo_id);
            }
            LeftDownDeferred::ToggleMemoPin {
                memo_id,
                pinned,
                anchor,
            } => {
                if pinned {
                    memo_win::open_or_focus_memo_window(core_cell, &memo_id, anchor);
                } else {
                    memo_win::close_memo_window(core_cell, &memo_id);
                }
            }
            LeftDownDeferred::ConfirmDeleteMemo { memo_id } => {
                confirm_and_delete_memo(core_cell, &memo_id);
            }
        }
    }
}

fn confirm_and_delete_memo(core_cell: &RefCell<AppCore>, memo_id: &str) {
    let is_zh = core_cell
        .try_borrow()
        .map(|c| c.config.is_zh())
        .unwrap_or(true);
    let title = if is_zh { "删除便签" } else { "Delete Sticky Note" };
    let body = if is_zh {
        "确定要删除这条便签吗？删除后将无法恢复。"
    } else {
        "Delete this sticky note? This cannot be undone."
    };
    let tw: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let bw: Vec<u16> = body.encode_utf16().chain(std::iter::once(0)).collect();

    if let Ok(mut core) = core_cell.try_borrow_mut() {
        core.panel.menu_open = true;
    }
    let ans = unsafe {
        MessageBoxW(
            None,
            PCWSTR(bw.as_ptr()),
            PCWSTR(tw.as_ptr()),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        )
    };
    if let Ok(mut core) = core_cell.try_borrow_mut() {
        core.panel.menu_open = false;
    }
    if ans == IDYES {
        memo_win::close_memo_window(core_cell, memo_id);
        if let Ok(mut core) = core_cell.try_borrow_mut() {
            core.discard_card(memo_id, false);
            clamp_panel_scroll(&mut core);
            render_and_present(&mut core);
            ensure_anim_running(&mut core.panel);
        }
    }
}

enum DeferredShellAction {
    OpenUrl(String),
    OpenFile(std::path::PathBuf),
    Markup(crate::app::MarkupAction),
    RevealInExplorer(std::path::PathBuf),
}

impl DeferredShellAction {
    fn run(self) {
        match self {
            DeferredShellAction::OpenUrl(url) => shell_ops::open_url(&url),
            DeferredShellAction::OpenFile(path) => shell_ops::open_file(&path),
            DeferredShellAction::Markup(crate::app::MarkupAction::OpenUrl(url)) => {
                shell_ops::open_url(&url);
            }
            DeferredShellAction::Markup(crate::app::MarkupAction::EditImage { path, worker }) => {
                if shell_ops::open_for_markup(&path) {
                    if let Some(w) = worker {
                        w.watch_markup(path);
                    }
                }
            }
            DeferredShellAction::RevealInExplorer(path) => shell_ops::reveal_in_explorer(&path),
        }
    }
}

fn handle_left_up(core_cell: &RefCell<AppCore>, hwnd: HWND) {
    unsafe {
        let _ = KillTimer(hwnd, ID_TIMER_LONG_PRESS);
    }
    let open_memo = {
        let Ok(mut core) = core_cell.try_borrow_mut() else {
            return;
        };
        let mut to_open: Option<(String, Option<POINT>)> = None;

        if let Some(pid) = core.panel.press_item_id.take() {
            let row_idx = core.panel.press_row_idx.take();
            let down_pos = core.panel.press_down_pos.take();
            let did_lp = core.panel.did_long_press;

            if let Some(c) = core.state.find_card_mut(&pid) {
                c.pressed = false;
            }
            if !did_lp && down_pos.is_some() {
                let card_kind = core.state.find_card(&pid).map(|c| (c.is_memo(), c.is_note()));
                match card_kind {
                    Some((true, _)) => {
                        let anchor = memo_card_popup_anchor(&core, &pid);
                        to_open = Some((pid, anchor));
                    }
                    Some((_, true)) => {
                        if let Some(ri) = row_idx {
                            let snip_id = core
                                .state
                                .find_card(&pid)
                                .and_then(|c| c.snippets.get(ri))
                                .map(|s| s.id.clone());
                            if let Some(sid) = snip_id {
                                core.copy_snippet(&sid, &pid, ri);
                            }
                        }
                    }
                    Some((false, false)) => {
                        core.copy_screenshot(&pid);
                    }
                    None => {}
                }
                render_and_present(&mut core);
                ensure_anim_running(&mut core.panel);
            }
        }
        core.panel.press_down_pos = None;
        core.panel.press_row_idx = None;
        core.panel.did_long_press = false;
        to_open
    };
    if let Some((mid, anchor)) = open_memo {
        memo_win::open_or_focus_memo_window(core_cell, &mid, anchor);
    }
}

fn handle_left_dblclick(core_cell: &RefCell<AppCore>, hwnd: HWND, lparam: LPARAM) {
    unsafe {
        let _ = KillTimer(hwnd, ID_TIMER_LONG_PRESS);
    }
    let action = {
        let Ok(mut core) = core_cell.try_borrow_mut() else {
            return;
        };
        let dip_pt = lparam_to_dip(lparam, core.panel.dpi_scale());
        core.panel.press_down_pos = None;
        core.panel.press_item_id = None;
        core.panel.press_row_idx = None;

        let Some(hit) = hit_test_in_panel(&core, dip_pt) else {
            return;
        };
        if hit.part != HitPart::Card {
            return;
        }
        let Some(cid) = hit.card_id else {
            return;
        };
        core.state.find_card(&cid).and_then(|card| {
            if card.is_memo() {
                None
            } else if card.is_note() {
                hit.row_idx
                    .and_then(|ri| card.snippets.get(ri))
                    .filter(|snip| snip.is_url)
                    .map(|snip| DeferredShellAction::OpenUrl(snip.text.clone()))
            } else {
                card.path
                    .as_ref()
                    .filter(|p| p.exists())
                    .map(|p| DeferredShellAction::OpenFile(p.clone()))
            }
        })
    };
    if let Some(a) = action {
        a.run();
    }
}

fn handle_long_press_timeout(core_cell: &RefCell<AppCore>, hwnd: HWND) {
    unsafe {
        let _ = KillTimer(hwnd, ID_TIMER_LONG_PRESS);
    }
    let action = {
        let Ok(mut core) = core_cell.try_borrow_mut() else {
            return;
        };
        let Some(pid) = core.panel.press_item_id.take() else {
            return;
        };
        core.panel.did_long_press = true;
        core.panel.press_down_pos = None;
        core.panel.press_row_idx = None;
        if let Some(c) = core.state.find_card_mut(&pid) {
            c.pressed = false;
        }
        render_and_present(&mut core);
        core.prepare_markup_action(&pid).map(DeferredShellAction::Markup)
    };
    if let Some(a) = action {
        a.run();
    }
}

fn handle_wheel(core_cell: &RefCell<AppCore>, hwnd: HWND, wparam: WPARAM, lparam: LPARAM, horizontal: bool) {
    let Ok(mut core) = core_cell.try_borrow_mut() else {
        return;
    };
    let mut screen_pt = POINT {
        x: (lparam.0 & 0xFFFF) as i16 as i32,
        y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
    };
    unsafe {
        let _ = ScreenToClient(hwnd, &mut screen_pt);
    }
    let dip_pt = Pt::new(
        screen_pt.x as f32 / core.panel.dpi_scale(),
        screen_pt.y as f32 / core.panel.dpi_scale(),
    );
    let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32;
    if delta == 0.0 {
        return;
    }

    if !horizontal {
        if let Some(hit) = hit_test_in_panel(&core, dip_pt) {
            if let Some(cid) = hit.card_id {
                if let Some(c) = core.state.find_card_mut(&cid) {
                    if c.is_note() && !c.falling && c.max_scroll_y() > 0.0 {
                        c.scroll_by(delta * 0.45);
                        ensure_anim_running(&mut core.panel);
                        return;
                    }
                }
            }
        }
    }

    core.panel.target_scroll_x += delta * 1.05;
    clamp_panel_scroll(&mut core);
    ensure_anim_running(&mut core.panel);
}

fn show_card_context_menu(core_cell: &RefCell<AppCore>, hwnd: HWND, lparam: LPARAM) {
    #[derive(Clone)]
    enum MenuCtx {
        Memo {
            card_id: String,
            pinned: bool,
            color_idx: u8,
            is_empty: bool,
        },
        Note {
            card_id: String,
            snip_id: Option<String>,
            snip_url: Option<String>,
            row_idx: Option<usize>,
        },
        Shot {
            card_id: String,
            in_inbox: bool,
        },
    }

    let (ctx, is_zh, cursor) = {
        let Ok(mut core) = core_cell.try_borrow_mut() else {
            return;
        };
        if core.panel.menu_open {
            return;
        }
        let dip_pt = lparam_to_dip(lparam, core.panel.dpi_scale());
        let Some(hit) = hit_test_in_panel(&core, dip_pt) else {
            return;
        };
        let Some(cid) = hit.card_id else {
            return;
        };
        let is_zh = core.config.is_zh();
        let Some(card) = core.state.find_card(&cid) else {
            return;
        };
        let ctx = if card.is_memo() {
            MenuCtx::Memo {
                card_id: cid,
                pinned: card.memo_pinned,
                color_idx: card.memo_color_idx,
                is_empty: card.memo_content.trim().is_empty(),
            }
        } else if card.is_note() {
            let (snip_id, snip_url, row_idx) = if let Some(ri) = hit.row_idx {
                if let Some(snip) = card.snippets.get(ri) {
                    (
                        Some(snip.id.clone()),
                        if snip.is_url { Some(snip.text.clone()) } else { None },
                        Some(ri),
                    )
                } else {
                    (None, None, None)
                }
            } else {
                (None, None, None)
            };
            MenuCtx::Note {
                card_id: cid,
                snip_id,
                snip_url,
                row_idx,
            }
        } else {
            let in_inbox = core.is_card_in_inbox(&cid);
            MenuCtx::Shot {
                card_id: cid,
                in_inbox,
            }
        };

        core.panel.menu_open = true;
        let mut pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        (ctx, is_zh, pt)
    };

    const CMD_COPY_ROW: usize = 101;
    const CMD_OPEN_URL: usize = 102;
    const CMD_DEL_ROW: usize = 103;
    const CMD_CLEAR_PAGE: usize = 104;
    const CMD_CLEAR_ALL_NOTES: usize = 105;
    const CMD_PIN_TO_MEMO: usize = 106;

    const CMD_SHOT_COPY: usize = 201;
    const CMD_SHOT_OPEN: usize = 202;
    const CMD_SHOT_EDIT: usize = 203;
    const CMD_SHOT_REVEAL: usize = 204;
    const CMD_SHOT_DESKTOP: usize = 205;
    const CMD_SHOT_DISCARD: usize = 206;
    const CMD_SHOT_TRASH: usize = 207;

    const CMD_MEMO_EDIT: usize = 301;
    const CMD_MEMO_PIN: usize = 302;
    const CMD_MEMO_COPY: usize = 303;
    const CMD_MEMO_COLOR_BASE: usize = 310; // 310..314
    const CMD_MEMO_DELETE: usize = 320;

    let cmd = unsafe {
        let Ok(hmenu) = CreatePopupMenu() else {
            if let Ok(mut core) = core_cell.try_borrow_mut() {
                core.panel.menu_open = false;
            }
            return;
        };
        let add_item_flags =
            |flags: windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS, id: usize, text: &str| {
                let w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
                let _ = AppendMenuW(hmenu, flags, id, PCWSTR(w.as_ptr()));
            };
        let add_item = |id: usize, text: &str| {
            add_item_flags(MF_STRING, id, text);
        };

        match &ctx {
            MenuCtx::Memo { pinned, color_idx, .. } => {
                add_item(CMD_MEMO_EDIT, if is_zh { "编辑便签" } else { "Edit note" });
                add_item(
                    CMD_MEMO_PIN,
                    if *pinned {
                        if is_zh { "从桌面收回" } else { "Unpin from desktop" }
                    } else if is_zh {
                        "贴到桌面"
                    } else {
                        "Pin to desktop"
                    },
                );
                add_item(CMD_MEMO_COPY, if is_zh { "复制全文" } else { "Copy all" });
                let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
                for c_idx in 0..4u8 {
                    let flags = MF_STRING
                        | if *color_idx % 4 == c_idx {
                            MF_CHECKED
                        } else {
                            MF_UNCHECKED
                        };
                    add_item_flags(
                        flags,
                        CMD_MEMO_COLOR_BASE + c_idx as usize,
                        memo_color_name(c_idx, is_zh),
                    );
                }
                let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
                add_item(CMD_MEMO_DELETE, if is_zh { "删除便签" } else { "Delete note" });
            }
            MenuCtx::Note { card_id, snip_id, snip_url, .. } => {
                if snip_id.is_some() {
                    let preview = core_cell
                        .try_borrow()
                        .ok()
                        .and_then(|core| {
                            core.state
                                .find_card(card_id)
                                .and_then(|c| c.snippets.iter().find(|s| Some(&s.id) == snip_id.as_ref()))
                                .map(|s| {
                                    let chars: Vec<char> = s.text.chars().collect();
                                    if chars.len() > 14 {
                                        format!("{}...", chars[..14].iter().collect::<String>())
                                    } else {
                                        s.text.clone()
                                    }
                                })
                        })
                        .unwrap_or_default();
                    let lbl = if is_zh {
                        format!("复制：\"{preview}\"")
                    } else {
                        format!("Copy: \"{preview}\"")
                    };
                    add_item(CMD_COPY_ROW, &lbl);
                    if snip_url.is_some() {
                        add_item(CMD_OPEN_URL, if is_zh { "在浏览器中打开链接" } else { "Open link" });
                    }
                    add_item(CMD_PIN_TO_MEMO, if is_zh { "固定为便签" } else { "Pin as sticky note" });
                    add_item(CMD_DEL_ROW, if is_zh { "删除此条" } else { "Delete snippet" });
                    let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
                }
                add_item(CMD_CLEAR_PAGE, if is_zh { "清空此页剪贴文本" } else { "Clear this clipboard card" });
                add_item(CMD_CLEAR_ALL_NOTES, if is_zh { "清空所有剪贴文本" } else { "Clear all clipboard text" });
            }
            MenuCtx::Shot { in_inbox, .. } => {
                add_item(CMD_SHOT_COPY, if is_zh { "复制" } else { "Copy" });
                add_item(CMD_SHOT_OPEN, if is_zh { "打开" } else { "Open" });
                add_item(CMD_SHOT_EDIT, if is_zh { "编辑 / 标记" } else { "Markup / Edit" });
                add_item(CMD_SHOT_REVEAL, if is_zh { "在文件资源管理器中显示" } else { "Show in File Explorer" });
                if *in_inbox {
                    add_item(CMD_SHOT_DESKTOP, if is_zh { "保存到桌面" } else { "Save to Desktop" });
                }
                let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
                if *in_inbox {
                    add_item(CMD_SHOT_DISCARD, if is_zh { "删除" } else { "Delete" });
                } else {
                    add_item(CMD_SHOT_DISCARD, if is_zh { "取下" } else { "Take down" });
                    add_item(CMD_SHOT_TRASH, if is_zh { "移至回收站" } else { "Move to Trash" });
                }
            }
        }

        let _ = SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenuEx(
            hmenu,
            (TPM_LEFTALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD).0,
            cursor.x,
            cursor.y,
            hwnd,
            None,
        );
        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(hmenu);
        chosen.0 as usize
    };

    enum MenuPostMemoAction {
        None,
        Open { memo_id: String, anchor: Option<POINT> },
        TogglePin { memo_id: String, pinned: bool, anchor: Option<POINT> },
        Sync(String),
        ConfirmDelete(String),
    }

    let (deferred, memo_post) = {
        let Ok(mut core) = core_cell.try_borrow_mut() else {
            return;
        };
        core.panel.menu_open = false;
        let mut deferred: Option<DeferredShellAction> = None;
        let mut memo_post = MenuPostMemoAction::None;
        match (ctx, cmd) {
            (MenuCtx::Memo { card_id, .. }, CMD_MEMO_EDIT) => {
                let anchor = memo_card_popup_anchor(&core, &card_id);
                memo_post = MenuPostMemoAction::Open { memo_id: card_id, anchor };
            }
            (MenuCtx::Memo { card_id, pinned, .. }, CMD_MEMO_PIN) => {
                let next = !pinned;
                if core.state.set_memo_pinned(&card_id, next) {
                    core.save_notes();
                    if next {
                        sound::play_tink(core.config.data.sound_on);
                    } else {
                        sound::play_pop(core.config.data.sound_on);
                    }
                    render_and_present(&mut core);
                    ensure_anim_running(&mut core.panel);
                    let anchor = memo_card_popup_anchor(&core, &card_id);
                    memo_post = MenuPostMemoAction::TogglePin {
                        memo_id: card_id,
                        pinned: next,
                        anchor,
                    };
                }
            }
            (MenuCtx::Memo { card_id, .. }, CMD_MEMO_COPY) => {
                core.copy_memo(&card_id);
                render_and_present(&mut core);
                ensure_anim_running(&mut core.panel);
            }
            (MenuCtx::Memo { card_id, .. }, c)
                if (CMD_MEMO_COLOR_BASE..CMD_MEMO_COLOR_BASE + 4).contains(&c) =>
            {
                let color_idx = (c - CMD_MEMO_COLOR_BASE) as u8;
                if core.state.set_memo_color(&card_id, color_idx) {
                    core.save_notes();
                    render_and_present(&mut core);
                    memo_post = MenuPostMemoAction::Sync(card_id);
                }
            }
            (MenuCtx::Memo { card_id, is_empty, .. }, CMD_MEMO_DELETE) => {
                if is_empty {
                    core.discard_card(&card_id, false);
                    clamp_panel_scroll(&mut core);
                    render_and_present(&mut core);
                    ensure_anim_running(&mut core.panel);
                } else {
                    memo_post = MenuPostMemoAction::ConfirmDelete(card_id);
                }
            }
            (MenuCtx::Note { card_id, snip_id: Some(sid), row_idx: Some(ri), .. }, CMD_COPY_ROW) => {
                core.copy_snippet(&sid, &card_id, ri);
                render_and_present(&mut core);
                ensure_anim_running(&mut core.panel);
            }
            (MenuCtx::Note { snip_url: Some(url), .. }, CMD_OPEN_URL) => {
                deferred = Some(DeferredShellAction::OpenUrl(url));
            }
            (MenuCtx::Note { snip_id: Some(sid), .. }, CMD_PIN_TO_MEMO) => {
                if let Some(txt) = core
                    .state
                    .text_snippets
                    .iter()
                    .find(|s| s.id == sid)
                    .map(|s| s.text.clone())
                {
                    let color_idx = (core.state.memos.len() % 4) as u8;
                    core.state.add_memo(txt, color_idx);
                    core.save_notes();
                    sound::play_tink(core.config.data.sound_on);
                    core.panel.target_scroll_x = 0.0;
                    core.panel.scroll_x = 0.0;
                    render_and_present(&mut core);
                    ensure_anim_running(&mut core.panel);
                }
            }
            (MenuCtx::Note { snip_id: Some(sid), .. }, CMD_DEL_ROW) => {
                core.remove_snippet(&sid);
                clamp_panel_scroll(&mut core);
                render_and_present(&mut core);
                sync_selection_hotkeys(&mut core);
            }
            (MenuCtx::Note { card_id, .. }, CMD_CLEAR_PAGE) => {
                core.discard_card(&card_id, false);
                clamp_panel_scroll(&mut core);
                render_and_present(&mut core);
                ensure_anim_running(&mut core.panel);
                sync_selection_hotkeys(&mut core);
            }
            (MenuCtx::Note { .. }, CMD_CLEAR_ALL_NOTES) => {
                core.state.clear_all_notes();
                core.save_state();
                clamp_panel_scroll(&mut core);
                render_and_present(&mut core);
                sync_selection_hotkeys(&mut core);
            }
            (MenuCtx::Shot { card_id, .. }, CMD_SHOT_COPY) => {
                core.copy_screenshot(&card_id);
                render_and_present(&mut core);
                ensure_anim_running(&mut core.panel);
            }
            (MenuCtx::Shot { card_id, .. }, CMD_SHOT_OPEN) => {
                if let Some(p) = core.state.find_card(&card_id).and_then(|c| c.path.clone()) {
                    deferred = Some(DeferredShellAction::OpenFile(p));
                }
            }
            (MenuCtx::Shot { card_id, .. }, CMD_SHOT_EDIT) => {
                deferred = core.prepare_markup_action(&card_id).map(DeferredShellAction::Markup);
            }
            (MenuCtx::Shot { card_id, .. }, CMD_SHOT_REVEAL) => {
                if let Some(p) = core.state.find_card(&card_id).and_then(|c| c.path.clone()) {
                    deferred = Some(DeferredShellAction::RevealInExplorer(p));
                }
            }
            (MenuCtx::Shot { card_id, .. }, CMD_SHOT_DESKTOP) => {
                core.save_card_to_desktop(&card_id);
                clamp_panel_scroll(&mut core);
                render_and_present(&mut core);
                ensure_anim_running(&mut core.panel);
            }
            (MenuCtx::Shot { card_id, .. }, CMD_SHOT_DISCARD) => {
                core.discard_card(&card_id, false);
                clamp_panel_scroll(&mut core);
                render_and_present(&mut core);
                ensure_anim_running(&mut core.panel);
                sync_selection_hotkeys(&mut core);
            }
            (MenuCtx::Shot { card_id, .. }, CMD_SHOT_TRASH) => {
                if let Some(p) = core.state.find_card(&card_id).and_then(|c| c.path.clone()) {
                    if p.exists() {
                        core.recycle_paths(vec![p]);
                    }
                    sound::play_trash(core.config.data.sound_on);
                    core.drop_card_only(&card_id, true);
                    clamp_panel_scroll(&mut core);
                    render_and_present(&mut core);
                    ensure_anim_running(&mut core.panel);
                    sync_selection_hotkeys(&mut core);
                }
            }
            _ => {}
        }
        (deferred, memo_post)
    };
    match memo_post {
        MenuPostMemoAction::None => {}
        MenuPostMemoAction::Open { memo_id, anchor } => {
            memo_win::open_or_focus_memo_window(core_cell, &memo_id, anchor);
        }
        MenuPostMemoAction::TogglePin { memo_id, pinned, anchor } => {
            if pinned {
                memo_win::open_or_focus_memo_window(core_cell, &memo_id, anchor);
            } else {
                memo_win::close_memo_window(core_cell, &memo_id);
            }
        }
        MenuPostMemoAction::Sync(memo_id) => {
            memo_win::sync_open_memo_window(core_cell, &memo_id);
        }
        MenuPostMemoAction::ConfirmDelete(memo_id) => {
            confirm_and_delete_memo(core_cell, &memo_id);
        }
    }
    if let Some(a) = deferred {
        a.run();
    }
}

pub unsafe extern "system" fn panel_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CREATE {
        let cs = &*(lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        return LRESULT(0);
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<AppCore>;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let core_cell = &*ptr;

    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),

        WM_NCHITTEST => {
            let Ok(core) = core_cell.try_borrow() else {
                return LRESULT(HTTRANSPARENT as isize);
            };
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut pt);
            let dip = Pt::new(
                pt.x as f32 / core.panel.dpi_scale(),
                pt.y as f32 / core.panel.dpi_scale(),
            );
            if hit_test_in_panel(&core, dip).is_some() {
                LRESULT(HTCLIENT as isize)
            } else {
                LRESULT(HTTRANSPARENT as isize)
            }
        }

        WM_SETCURSOR => {
            let interactive = core_cell
                .try_borrow()
                .map(|c| c.panel.hovered_part.is_some())
                .unwrap_or(false);
            let cur_id = if interactive { IDC_HAND } else { IDC_ARROW };
            if let Ok(hcur) = LoadCursorW(None, cur_id) {
                SetCursor(hcur);
            }
            LRESULT(1)
        }

        WM_MOUSEMOVE => {
            handle_mouse_move(core_cell, hwnd, lparam);
            LRESULT(0)
        }

        WM_MOUSELEAVE => {
            if let Ok(mut core) = core_cell.try_borrow_mut() {
                core.panel.tracking_leave = false;
                if clear_hover_states(&mut core) {
                    render_and_present(&mut core);
                }
            }
            LRESULT(0)
        }

        WM_LBUTTONDOWN => {
            handle_left_down(core_cell, hwnd, lparam);
            LRESULT(0)
        }

        WM_LBUTTONUP => {
            handle_left_up(core_cell, hwnd);
            LRESULT(0)
        }

        WM_LBUTTONDBLCLK => {
            handle_left_dblclick(core_cell, hwnd, lparam);
            LRESULT(0)
        }

        WM_RBUTTONUP => {
            show_card_context_menu(core_cell, hwnd, lparam);
            LRESULT(0)
        }

        WM_MOUSEWHEEL => {
            handle_wheel(core_cell, hwnd, wparam, lparam, false);
            LRESULT(0)
        }

        WM_MOUSEHWHEEL => {
            handle_wheel(core_cell, hwnd, wparam, lparam, true);
            LRESULT(0)
        }

        WM_TIMER => {
            match wparam.0 {
                ID_TIMER_ANIM => {
                    if let Ok(mut core) = core_cell.try_borrow_mut() {
                        on_anim_tick(&mut core);
                    }
                }
                ID_TIMER_HOVER => {
                    if let Ok(mut core) = core_cell.try_borrow_mut() {
                        on_hover_tick(&mut core);
                    }
                }
                ID_TIMER_GUST => {
                    if let Ok(mut core) = core_cell.try_borrow_mut() {
                        on_gust_tick(&mut core);
                    }
                }
                ID_TIMER_LONG_PRESS => {
                    handle_long_press_timeout(core_cell, hwnd);
                }
                ID_TIMER_STARTUP_PEEK => {
                    if let Ok(mut core) = core_cell.try_borrow_mut() {
                        let _ = KillTimer(hwnd, ID_TIMER_STARTUP_PEEK);
                        if core.state.live_count() > 0 {
                            reveal_panel(&mut core, false, 2.5);
                        }
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }

        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
