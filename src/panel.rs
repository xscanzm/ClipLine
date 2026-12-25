use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_CONTROL, VK_CONTROL, VK_ESCAPE, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetCursorPos, KillTimer, LoadCursorW, SetCursor, SetTimer,
    SetWindowPos, ShowWindow, CS_DBLCLKS, HTCLIENT, HTTRANSPARENT, HWND_TOPMOST, IDC_ARROW,
    IDC_HAND, IDYES, MA_NOACTIVATE, MB_DEFBUTTON2, MB_ICONQUESTION, MB_YESNO, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, WM_CREATE,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEHWHEEL,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST, WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::app::{run_action, Action, AppCore, SideEffect, HOTKEY_COPY_SEL, HOTKEY_ESC_SEL, HOTKEY_UNDO_SEL};
use crate::i18n::{memo_color_name, t};
use crate::imaging::{image_file_to_dib_bytes, StitchDir};
use crate::layout::{
    compute_card_layouts, compute_panel_metrics, get_scroll_bounds, hit_test, sync_card_anchors,
    HitPart, Pt, BASE_PANEL_HEIGHT,
};
use crate::model::{now_unix_secs, rand_range_f32};
use crate::storage::get_inbox_dir;
use crate::sys::{is_fullscreen_active, is_in_inbox, is_screenshot_tool_active};
use crate::transfer;
use crate::win::{get_userdata, is_key_down, lparam_pt, monitor_from_point, msg_box, register_class, stash_create_userdata, track_mouse_leave, MenuBuilder, MonitorInfo, SlideAnim, SlideMode};

const WM_MOUSELEAVE: u32 = 0x02A3;
pub const ID_TIMER_ANIM: usize = 1;
pub const ID_TIMER_HOVER: usize = 2;
pub const ID_TIMER_GUST: usize = 3;
pub const ID_TIMER_LONG_PRESS: usize = 4;
pub const ID_TIMER_STARTUP_PEEK: usize = 5;

pub struct PanelState {
    pub hwnd: HWND, pub mon: MonitorInfo, pub width_dip: f32, pub height_dip: f32, pub shot_capsule_y: f32,
    pub is_revealed: bool, pub pinned: bool, pub peek_until: Option<Instant>,
    pub hot_zone_since: Option<Instant>, pub away_since: Option<Instant>, pub hover_interval_ms: u32,
    pub last_cursor_pos: Option<(i32, i32)>, pub anim: SlideAnim, pub scroll_x: f32, pub target_scroll_x: f32,
    pub anim_running: bool, pub last_tick_time: Instant, pub gust_scheduled: bool, pub menu_open: AtomicBool,
    pub sel_hotkeys_registered: bool, pub undo_hotkey_registered: bool,
    pub hovered_item_id: Option<String>, pub hovered_part: Option<HitPart>,
    pub press_down_pos: Option<Pt>, pub press_item_id: Option<String>, pub press_row_idx: Option<usize>,
    pub did_long_press: bool, pub tracking_leave: bool,
}

impl PanelState {
    pub fn new() -> Self {
        Self {
            hwnd: HWND::default(), mon: MonitorInfo::default(), width_dip: 1920.0, height_dip: BASE_PANEL_HEIGHT,
            shot_capsule_y: 312.0, is_revealed: false, pinned: false, peek_until: None, hot_zone_since: None,
            away_since: None, hover_interval_ms: 0, last_cursor_pos: None, anim: SlideAnim::new(-BASE_PANEL_HEIGHT, 0.24),
            scroll_x: 0.0, target_scroll_x: 0.0, anim_running: false, last_tick_time: Instant::now(),
            gust_scheduled: false, menu_open: AtomicBool::new(false), sel_hotkeys_registered: false,
            undo_hotkey_registered: false, hovered_item_id: None, hovered_part: None,
            press_down_pos: None, press_item_id: None, press_row_idx: None, did_long_press: false, tracking_leave: false,
        }
    }
    pub fn dpi_scale(&self) -> f32 { self.mon.scale() }
    pub fn window_pixel_size(&self) -> (i32, i32) { ((self.mon.monitor.right - self.mon.monitor.left).max(1), (self.height_dip * self.dpi_scale()).round().max(1.0) as i32) }
    pub fn window_pixel_pos(&self) -> (i32, i32) { (self.mon.monitor.left, self.mon.monitor.top + (self.anim.offset_y * self.dpi_scale()).round() as i32) }
    pub fn place_on_monitor(&mut self, cursor: POINT) { self.mon = monitor_from_point(cursor); self.width_dip = (self.mon.monitor.right - self.mon.monitor.left).max(1) as f32 / self.dpi_scale(); }
    pub fn cursor_inside_zone(&self, pos: POINT) -> bool {
        pos.x >= self.mon.monitor.left && pos.x <= self.mon.monitor.right && pos.y >= self.mon.monitor.top && pos.y <= self.mon.monitor.top + ((self.height_dip + 14.0) * self.dpi_scale()).round() as i32
    }
}

pub fn register_and_create_panel(core_ptr: *const RefCell<AppCore>) -> windows::core::Result<HWND> {
    unsafe {
        let cls = w!("ClipLinePanelClass");
        let hinst = register_class(cls, Some(panel_wnd_proc), IDC_ARROW, CS_DBLCLKS, false)?;
        CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED, cls, w!("ClipLinePanel"), WS_POPUP, 0, -(BASE_PANEL_HEIGHT as i32), 1920, BASE_PANEL_HEIGHT as i32, None, None, hinst, Some(core_ptr as *const _))
    }
}

pub fn set_hover_timer_interval(panel: &mut PanelState, interval_ms: u32) {
    if panel.hover_interval_ms != interval_ms && !panel.hwnd.0.is_null() { panel.hover_interval_ms = interval_ms; unsafe { SetTimer(panel.hwnd, ID_TIMER_HOVER, interval_ms, None); } }
}
pub fn ensure_anim_running(panel: &mut PanelState) {
    if !panel.anim_running && !panel.hwnd.0.is_null() { (panel.anim_running, panel.last_tick_time) = (true, Instant::now()); unsafe { SetTimer(panel.hwnd, ID_TIMER_ANIM, 16, None); } }
}
pub fn stop_anim_timer(panel: &mut PanelState) {
    if panel.anim_running && !panel.hwnd.0.is_null() { panel.anim_running = false; unsafe { let _ = KillTimer(panel.hwnd, ID_TIMER_ANIM); } }
}
pub fn schedule_gust_if_revealed(panel: &mut PanelState) {
    if panel.is_revealed && !panel.gust_scheduled && !panel.hwnd.0.is_null() { panel.gust_scheduled = true; unsafe { SetTimer(panel.hwnd, ID_TIMER_GUST, rand_range_f32(7000.0, 16000.0) as u32, None); } }
}

pub fn sync_selection_hotkeys(core: &mut AppCore) {
    let mut pos = POINT::default();
    let can = core.panel.is_revealed && unsafe { GetCursorPos(&mut pos).is_ok() } && core.panel.cursor_inside_zone(pos) && !core.memo_wins.any_focused();
    let (want_sel, want_undo) = (can && core.state.has_any_selection(), can && core.state.undo.is_some());
    unsafe {
        if want_sel != core.panel.sel_hotkeys_registered {
            core.panel.sel_hotkeys_registered = if want_sel {
                RegisterHotKey(core.msg_hwnd, HOTKEY_COPY_SEL, MOD_CONTROL, 0x43).is_ok()
                    | RegisterHotKey(core.msg_hwnd, HOTKEY_ESC_SEL, HOT_KEY_MODIFIERS(0), VK_ESCAPE.0 as u32).is_ok()
            } else {
                let _ = (UnregisterHotKey(core.msg_hwnd, HOTKEY_COPY_SEL), UnregisterHotKey(core.msg_hwnd, HOTKEY_ESC_SEL));
                false
            };
        }
        if want_undo != core.panel.undo_hotkey_registered {
            core.panel.undo_hotkey_registered = if want_undo { RegisterHotKey(core.msg_hwnd, HOTKEY_UNDO_SEL, MOD_CONTROL, 0x5A).is_ok() }
            else { let _ = UnregisterHotKey(core.msg_hwnd, HOTKEY_UNDO_SEL); false };
        }
    }
}

pub fn clamp_panel_scroll(core: &mut AppCore) {
    let (min_s, max_s) = get_scroll_bounds(&core.state.visible_cards(), core.panel.width_dip);
    core.panel.target_scroll_x = core.panel.target_scroll_x.clamp(min_s, max_s);
}

pub fn render_and_present(core: &mut AppCore) {
    let cards = core.state.visible_cards();
    let layouts = compute_card_layouts(&cards, core.panel.width_dip, core.panel.scroll_x, core.state.rope_impulse);
    let (ph, cap_y) = compute_panel_metrics(&cards, &layouts, core.state.get_selected_screenshot_count() > 0);
    (core.panel.height_dip, core.panel.shot_capsule_y) = (ph, cap_y);
    let (w_px, h_px) = core.panel.window_pixel_size();
    if core.renderer.ensure_surface(w_px, h_px, core.panel.mon.dpi).is_ok() {
        let (dark, is_zh) = (core.is_dark_theme(), core.config.is_zh());
        let _ = core.renderer.render(&core.state, core.panel.scroll_x, dark, is_zh, core.panel.hovered_item_id.as_deref(), core.panel.hovered_part, now_unix_secs());
        let (x, y) = core.panel.window_pixel_pos();
        core.renderer.present_layered(core.panel.hwnd, x, y);
    }
}

pub fn reveal_panel(core: &mut AppCore, pinned: bool, peek_seconds: f32) {
    if !matches!(core.toast.kind, Some(crate::toast::ToastKind::Undo { .. })) { crate::toast::dismiss_toast(core); }
    if core.purge_expired_history() { clamp_panel_scroll(core); }
    let mut pt = POINT::default();
    unsafe { let _ = GetCursorPos(&mut pt); }
    core.panel.place_on_monitor(pt);
    if pinned { core.panel.pinned = true; }
    if peek_seconds > 0.0 {
        let until = Instant::now() + Duration::from_secs_f32(peek_seconds);
        core.panel.peek_until = Some(core.panel.peek_until.map_or(until, |p| p.max(until)));
    }
    (core.panel.away_since, core.panel.is_revealed) = (None, true);
    render_and_present(core);
    unsafe {
        let _ = ShowWindow(core.panel.hwnd, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(core.panel.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
    core.panel.anim.start_to(SlideMode::SlidingIn, 0.0);
    ensure_anim_running(&mut core.panel);
    set_hover_timer_interval(&mut core.panel, 33);
    schedule_gust_if_revealed(&mut core.panel);
    sync_selection_hotkeys(core);
}

pub fn retract_panel(core: &mut AppCore) {
    if !core.panel.is_revealed && core.panel.anim.mode != SlideMode::SlidingIn { return; }
    (core.panel.is_revealed, core.panel.pinned, core.panel.peek_until, core.panel.away_since) = (false, false, None, None);
    if core.panel.gust_scheduled && !core.panel.hwnd.0.is_null() {
        core.panel.gust_scheduled = false;
        unsafe { let _ = KillTimer(core.panel.hwnd, ID_TIMER_GUST); }
    }
    sync_selection_hotkeys(core);
    core.panel.anim.start_to(SlideMode::SlidingOut, -core.panel.height_dip);
    ensure_anim_running(&mut core.panel);
}

fn sync_and_render(core: &mut AppCore) { core.refresh_panel(false); }

pub fn toggle_panel(core: &mut AppCore) {
    if core.panel.is_revealed { retract_panel(core); } else { reveal_panel(core, true, 0.0); }
}

fn on_anim_tick(core: &mut AppCore) {
    let now_inst = Instant::now();
    let dt = (now_inst - core.panel.last_tick_time).as_secs_f32().clamp(0.001, 0.05);
    core.panel.last_tick_time = now_inst;
    let moved_only = core.panel.anim.mode != SlideMode::Idle;
    if moved_only {
        if let Some(SlideMode::SlidingOut) = core.panel.anim.tick(now_inst) {
            unsafe { let _ = ShowWindow(core.panel.hwnd, SW_HIDE); }
            core.renderer.release_surface();
            stop_anim_timer(&mut core.panel);
            set_hover_timer_interval(&mut core.panel, 250);
            return;
        }
    }
    sync_card_anchors(&mut core.state, core.panel.width_dip, core.panel.scroll_x);
    let mut need_repaint = core.state.update_physics(dt, now_unix_secs());
    let diff = core.panel.target_scroll_x - core.panel.scroll_x;
    if diff.abs() > 0.4 { core.panel.scroll_x += diff * 0.22; need_repaint = true; } else { core.panel.scroll_x = core.panel.target_scroll_x; }

    if need_repaint { render_and_present(core); }
    else if moved_only {
        let (x, y) = core.panel.window_pixel_pos();
        if core.renderer.has_surface() { core.renderer.move_layered(core.panel.hwnd, x, y); }
        else { unsafe { let _ = SetWindowPos(core.panel.hwnd, HWND_TOPMOST, x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER); } }
    } else { stop_anim_timer(&mut core.panel); }
}

fn on_hover_tick(core: &mut AppCore) {
    let now_inst = Instant::now();
    let mut pos = POINT::default();
    if unsafe { GetCursorPos(&mut pos) }.is_err() { return; }
    let exp = core.state.flush_expired_undo(now_inst);
    if !exp.is_empty() { core.recycle_paths(exp); sync_selection_hotkeys(core); }

    if !core.panel.is_revealed {
        let moved = core.panel.last_cursor_pos != Some((pos.x, pos.y));
        core.panel.last_cursor_pos = Some((pos.x, pos.y));
        if !moved && core.panel.hot_zone_since.is_none() { set_hover_timer_interval(&mut core.panel, 250); return; }
        core.panel.place_on_monitor(pos);
        let mon = core.panel.mon.monitor;
        let in_band = pos.x >= mon.left && pos.x <= mon.right && pos.y >= mon.top && pos.y <= mon.top + (5.0 * core.panel.dpi_scale()).round() as i32;
        if in_band {
            set_hover_timer_interval(&mut core.panel, 45);
            if now_inst.duration_since(*core.panel.hot_zone_since.get_or_insert(now_inst)).as_secs_f32() >= 0.25 {
                core.panel.hot_zone_since = None;
                if !is_fullscreen_active(core.panel.hwnd, mon) && !is_screenshot_tool_active() { reveal_panel(core, false, 0.0); }
            }
        } else {
            core.panel.hot_zone_since = None;
            set_hover_timer_interval(&mut core.panel, if !moved || (pos.y - mon.top).max(0) > 120 { 250 } else { 75 });
        }
    } else {
        set_hover_timer_interval(&mut core.panel, 33);
        let inside = core.panel.cursor_inside_zone(pos);
        if inside && core.panel.pinned { core.panel.pinned = false; }
        sync_selection_hotkeys(core);
        let busy = inside || core.panel.pinned || core.state.dragging_id.is_some()
            || core.panel.peek_until.is_some_and(|u| now_inst < u)
            || core.panel.menu_open.load(Ordering::Acquire) || core.memo_wins.has_popup_open();
        if busy { core.panel.away_since = None; }
        else if now_inst.duration_since(*core.panel.away_since.get_or_insert(now_inst)).as_secs_f32() >= 0.45 {
            core.panel.away_since = None;
            retract_panel(core);
        }
    }
}

#[inline] fn lparam_to_dip(lp: LPARAM, scale: f32) -> Pt { let p = lparam_pt(lp); Pt::new(p.x as f32 / scale, p.y as f32 / scale) }

fn hit_test_in_panel(core: &AppCore, dip_pt: Pt) -> Option<crate::layout::HitResult> {
    let cards = core.state.visible_cards();
    let layouts = compute_card_layouts(&cards, core.panel.width_dip, core.panel.scroll_x, core.state.rope_impulse);
    hit_test(dip_pt, &core.state, &cards, &layouts, core.panel.width_dip, core.panel.scroll_x, core.panel.height_dip, core.panel.shot_capsule_y)
}

pub fn memo_card_popup_anchor(core: &AppCore, memo_id: &str) -> Option<POINT> {
    let cards = core.state.visible_cards();
    let layouts = compute_card_layouts(&cards, core.panel.width_dip, core.panel.scroll_x, core.state.rope_impulse);
    let lay = layouts.get(cards.iter().position(|c| c.id == memo_id)?)?;
    let ((wx, wy), s) = (core.panel.window_pixel_pos(), core.panel.dpi_scale());
    Some(POINT { x: wx + (lay.card_rect.center_x() * s).round() as i32, y: wy + ((lay.card_rect.top + 8.0) * s).round() as i32 })
}

pub fn confirm_and_delete_memo(core_cell: &RefCell<AppCore>, memo_id: &str) {
    struct Guard<'a>(&'a AtomicBool);
    impl Drop for Guard<'_> { fn drop(&mut self) { self.0.store(false, Ordering::Release); } }
    let Ok((is_zh, flag_ref)) = core_cell.try_borrow().map(|c| {
        c.panel.menu_open.store(true, Ordering::Release);
        (c.config.is_zh(), &c.panel.menu_open as *const AtomicBool)
    }) else { return };
    let _guard = Guard(unsafe { &*flag_ref });
    let ans = unsafe {
        msg_box(None, t(is_zh, "删除便签", "Delete Sticky Note"), t(is_zh, "确定要删除这条便签吗？删除后可通过底部提示撤销。", "Delete this sticky note? You can undo within 5s."), MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2)
    };
    drop(_guard);
    if ans == IDYES {
        crate::float_win::close_memo_window(core_cell, memo_id);
        run_action(core_cell, Action::DiscardCard { card_id: memo_id.to_string(), force_memo: true });
    }
}

fn begin_press(core: &mut AppCore, hwnd: HWND, dip: Pt, cid: String, row: Option<usize>, arm_lp: bool) {
    (core.panel.press_down_pos, core.panel.press_item_id, core.panel.press_row_idx, core.panel.did_long_press) = (Some(dip), Some(cid.clone()), row, false);
    if let Some(c) = core.state.find_card_mut(&cid) { (c.anim.pressed, c.anim.press_start_time) = (true, now_unix_secs()); }
    if arm_lp { unsafe { SetTimer(hwnd, ID_TIMER_LONG_PRESS, 450, None); } }
    ensure_anim_running(&mut core.panel);
}

fn clear_hover_state(core: &mut AppCore) -> bool {
    let mut changed = core.panel.hovered_item_id.take().is_some() | core.panel.hovered_part.take().is_some();
    for c in core.state.visible_cards_mut() {
        if c.anim.hovered { c.anim.hovered = false; changed = true; }
        if let Some(cl) = c.as_clip_mut() { changed |= cl.hovered_row.take().is_some() | cl.hovered_del_row.take().is_some() | cl.hovered_pin_row.take().is_some(); }
        else if let Some(m) = c.as_memo_mut() { changed |= m.hovered_check_line.take().is_some(); }
    }
    changed
}

fn handle_mouse_move(core_cell: &RefCell<AppCore>, hwnd: HWND, lparam: LPARAM) {
    let drag_item: Option<(String, Option<usize>)> = {
        let Ok(mut core) = core_cell.try_borrow_mut() else { return };
        if !core.panel.tracking_leave { track_mouse_leave(hwnd); core.panel.tracking_leave = true; }
        let dip_pt = lparam_to_dip(lparam, core.panel.dpi_scale());
        let hit = hit_test_in_panel(&core, dip_pt);
        let (hit_id, hit_part, hit_row) = (hit.as_ref().and_then(|h| h.card_id.clone()), hit.as_ref().map(|h| h.part), hit.as_ref().and_then(|h| h.row_idx));
        let (hit_del, hit_pin) = (hit.as_ref().is_some_and(|h| h.is_row_del), hit.as_ref().is_some_and(|h| h.is_row_pin));
        let (mut changed, mut need_anim) = (false, false);

        for c in core.state.visible_cards_mut() {
            let should = hit_id.as_deref() == Some(c.id.as_str());
            if c.anim.hovered != should { (c.anim.hovered, changed, need_anim) = (should, true, true); }
            if let Some(cl) = c.as_clip_mut() {
                let (hr, hd, hp) = if should { (hit_row, hit_del.then_some(hit_row).flatten(), hit_pin.then_some(hit_row).flatten()) } else { (None, None, None) };
                if (cl.hovered_row, cl.hovered_del_row, cl.hovered_pin_row) != (hr, hd, hp) { (cl.hovered_row, cl.hovered_del_row, cl.hovered_pin_row, changed) = (hr, hd, hp, true); }
            } else if let Some(m) = c.as_memo_mut() {
                let hc = (should && hit_part == Some(HitPart::MemoCheckbox)).then_some(hit_row).flatten();
                if m.hovered_check_line != hc { m.hovered_check_line = hc; changed = true; }
            }
        }
        if core.panel.hovered_item_id != hit_id || core.panel.hovered_part != hit_part {
            (core.panel.hovered_item_id, core.panel.hovered_part, changed) = (hit_id, hit_part, true);
        }
        let drag_out = if let (Some(down), Some(pid), false) = (core.panel.press_down_pos, core.panel.press_item_id.clone(), core.panel.did_long_press) {
            if (dip_pt.x - down.x).hypot(dip_pt.y - down.y) > 6.0 {
                unsafe { let _ = KillTimer(hwnd, ID_TIMER_LONG_PRESS); }
                let ri = core.panel.press_row_idx.take();
                (core.panel.press_down_pos, core.panel.press_item_id) = (None, None);
                if let Some(c) = core.state.find_card_mut(&pid) { (c.anim.pressed, c.anim.dragging) = (false, true); }
                core.state.dragging_id = Some(pid.clone());
                changed = true;
                Some((pid, ri))
            } else { None }
        } else { None };
        if changed { render_and_present(&mut core); }
        if need_anim { ensure_anim_running(&mut core.panel); }
        drag_out
    };

    let Some((item_id, row_idx)) = drag_item else { return };
    enum Drag { Text(Option<String>, String), Files(Vec<PathBuf>), None }
    let payload = core_cell.try_borrow().ok().map(|core| match core.state.find_card(&item_id) {
        Some(c) if c.is_clip() => {
            let snips = core.state.page_snippets(c.as_clip().map(|d| d.page_index).unwrap_or(0));
            row_idx.and_then(|ri| snips.get(ri)).or_else(|| snips.first()).copied().map_or(Drag::None, |s| Drag::Text(Some(s.id.clone()), s.text.clone()))
        }
        Some(c) if c.is_memo() => {
            let txt = c.as_memo().map(|m| m.content.trim().to_string()).unwrap_or_default();
            if txt.is_empty() { Drag::None } else { Drag::Text(None, txt) }
        }
        Some(c) => {
            let sel = core.state.selected_screenshot_paths_ordered();
            if c.as_shot().and_then(|s| s.selected_order).is_some() && sel.len() > 1 { Drag::Files(sel) }
            else if let Some(p) = c.as_shot().map(|s| s.path.clone()).filter(|p| p.exists()) { Drag::Files(vec![p]) }
            else { Drag::None }
        }
        None => Drag::None,
    }).unwrap_or(Drag::None);

    let (dropped, sid, is_shot) = match payload {
        Drag::Text(sid, txt) => (transfer::start_text_drag(&txt), sid, false),
        Drag::Files(paths) => (transfer::start_files_drag(&paths, (paths.len() == 1).then(|| image_file_to_dib_bytes(&paths[0])).flatten()), None, true),
        Drag::None => (false, None, false),
    };
    if let Ok(mut core) = core_cell.try_borrow_mut() {
        if let Some(c) = core.state.find_card_mut(&item_id) { c.anim.dragging = false; }
        core.state.dragging_id = None;
        let mut need_save = core.state.prune_missing_screenshots();
        if dropped {
            let now = now_unix_secs();
            if is_shot { need_save |= core.state.touch_screenshot(&item_id, now); }
            else if let Some(s) = sid { need_save |= core.state.touch_snippets(&[s.as_str()], now); }
        }
        if need_save { core.save_state(); }
        sync_and_render(&mut core);
    }
}

fn handle_left_down(core_cell: &RefCell<AppCore>, hwnd: HWND, lparam: LPARAM) {
    let action = {
        let Ok(mut core) = core_cell.try_borrow_mut() else { return };
        let dip_pt = lparam_to_dip(lparam, core.panel.dpi_scale());
        let (is_ctrl, is_shift) = (is_key_down(VK_CONTROL.0), is_key_down(VK_SHIFT.0));
        let Some(hit) = hit_test_in_panel(&core, dip_pt) else { return };
        match hit.part {
            HitPart::NewMemoBtn => Some(Action::NewMemo { anchor: None }),
            HitPart::SearchBtn => Some(Action::ToggleOrOpenSearch),
            HitPart::ScrollLeft => Some(Action::ScrollPanel(280.0)),
            HitPart::ScrollRight => Some(Action::ScrollPanel(-280.0)),
            HitPart::MemoCheckbox => hit.card_id.and_then(|cid| hit.row_idx.map(|ri| Action::ToggleMemoCheckbox { memo_id: cid, line_idx: ri })),
            HitPart::MemoBtnPin => hit.card_id.map(Action::ToggleMemoPin),
            HitPart::MemoBtnCopy => hit.card_id.map(Action::CopyMemo),
            HitPart::ShotCapsuleCopy => Some(Action::CopySelectedShots),
            HitPart::ShotCapsuleStitchV => Some(Action::StitchSelected(StitchDir::Vertical)),
            HitPart::ShotCapsuleStitchH => Some(Action::StitchSelected(StitchDir::Horizontal)),
            HitPart::ShotCapsuleClose => Some(Action::ClearAllSelections),
            HitPart::ClipCapsuleCopy => hit.card_id.map(Action::CopySelectedSnippets),
            HitPart::ClipCapsuleClose | HitPart::ClipBtnExit => hit.card_id.map(Action::ClearClipSelection),
            HitPart::ClipBtnSelect => hit.card_id.map(|cid| Action::SetClipMultiSelect { card_id: cid, enable: true }),
            HitPart::ClipBtnAll => hit.card_id.map(Action::SelectAllClipSnippets),
            HitPart::Cross => hit.card_id.map(|cid| Action::DiscardCard { card_id: cid, force_memo: false }),
            HitPart::ShotCheck => hit.card_id.map(Action::ToggleShotSelect),
            HitPart::ShotQuickLook => hit.card_id.map(Action::OpenQuickLook),
            HitPart::ShotStar => hit.card_id.map(Action::ToggleStarShot),
            HitPart::ShotPin => hit.card_id.map(Action::TogglePinShot),
            HitPart::Card => {
                let Some(cid) = hit.card_id else { return };
                match core.state.find_card(&cid).map(|c| (c.is_memo(), c.is_clip())) {
                    Some((false, true)) => {
                        let page = core.state.find_card(&cid).and_then(|c| c.as_clip()).map(|d| d.page_index).unwrap_or(0);
                        if let (Some(ri), Some(sid)) = (hit.row_idx, hit.row_idx.and_then(|i| core.state.page_snippets(page).get(i).map(|s| s.id.clone()))) {
                            if hit.is_row_del { Some(Action::RemoveSnippet(sid)) }
                            else if hit.is_row_pin { Some(Action::TogglePinSnippet(sid)) }
                            else if is_ctrl || is_shift || core.state.find_card(&cid).and_then(|c| c.as_clip()).is_some_and(|d| d.multi_select) {
                                Some(Action::ToggleSelectSnippet { card_id: cid, row_idx: ri, range: is_shift })
                            } else { begin_press(&mut core, hwnd, dip_pt, cid, Some(ri), false); None }
                        } else { None }
                    }
                    Some((false, false)) if is_ctrl || is_shift => Some(if is_ctrl { Action::ToggleShotSelect(cid) } else { Action::RangeSelectShot(cid) }),
                    Some((is_m, _)) => { begin_press(&mut core, hwnd, dip_pt, cid, None, !is_m); None }
                    None => None,
                }
            }
            _ => None,
        }
    };
    if let Some(act) = action { run_action(core_cell, act); }
}

fn handle_left_up(core_cell: &RefCell<AppCore>, hwnd: HWND) {
    unsafe { let _ = KillTimer(hwnd, ID_TIMER_LONG_PRESS); }
    let (mut act, mut anchor_open) = (None, None);
    if let Ok(mut core) = core_cell.try_borrow_mut() {
        if let Some(pid) = core.panel.press_item_id.take() {
            let (row_idx, down, did_lp) = (core.panel.press_row_idx.take(), core.panel.press_down_pos.take(), core.panel.did_long_press);
            if let Some(c) = core.state.find_card_mut(&pid) { c.anim.pressed = false; }
            if !did_lp && down.is_some() {
                match core.state.find_card(&pid).map(|c| (c.is_memo(), c.is_clip())) {
                    Some((true, _)) => anchor_open = Some((pid.clone(), memo_card_popup_anchor(&core, &pid))),
                    Some((_, true)) => if let Some(ri) = row_idx {
                        let page = core.state.find_card(&pid).and_then(|c| c.as_clip()).map(|d| d.page_index).unwrap_or(0);
                        if let Some(sid) = core.state.page_snippets(page).get(ri).map(|s| s.id.clone()) {
                            act = Some(Action::CopySnippet { snippet_id: sid, card_id: pid, row_idx: ri });
                        }
                    },
                    Some((false, false)) => act = Some(Action::CopyShot(pid)),
                    None => {}
                }
                sync_and_render(&mut core);
            }
        }
        (core.panel.press_down_pos, core.panel.press_row_idx, core.panel.did_long_press) = (None, None, false);
    }
    if let Some((mid, anchor)) = anchor_open { crate::float_win::open_or_focus_memo_window(core_cell, &mid, anchor); }
    else if let Some(a) = act { run_action(core_cell, a); }
}

fn build_context_menu(core: &AppCore, hit: &crate::layout::HitResult) -> Option<(crate::win::MenuBuilder<CtxAct>, POINT)> {
    let cid = hit.card_id.as_ref()?.clone();
    let card = core.state.find_card(&cid)?;
    let is_zh = core.config.is_zh();
    let mut mb = MenuBuilder::new();
    if let Some(m) = card.as_memo() {
        mb = mb.item(t(is_zh, "编辑便签", "Edit note"), CtxAct::OpenMemo(cid.clone()))
            .item(if m.pinned_desktop { t(is_zh, "从桌面收回", "Unpin from desktop") } else { t(is_zh, "贴到桌面", "Pin to desktop") }, CtxAct::Act(Action::ToggleMemoPin(cid.clone())))
            .item(t(is_zh, "复制全文", "Copy all"), CtxAct::Act(Action::CopyMemo(cid.clone()))).sep();
        for c in 0..4u8 { mb = mb.checked(memo_color_name(c, is_zh), m.color_idx % 4 == c, CtxAct::Act(Action::SetMemoColor { memo_id: cid.clone(), color_idx: c })); }
        mb = mb.sep().item(t(is_zh, "删除便签", "Delete note"), CtxAct::Act(Action::DiscardCard { card_id: cid, force_memo: false }));
    } else if let Some(clip) = card.as_clip() {
        if let Some(s) = hit.row_idx.and_then(|ri| core.state.page_snippets(clip.page_index).get(ri).copied()) {
            let pv: String = if s.text.chars().count() > 14 { format!("{}...", s.text.chars().take(14).collect::<String>()) } else { s.text.clone() };
            mb = mb.item(if is_zh { format!("复制：\"{pv}\"") } else { format!("Copy: \"{pv}\"") }, CtxAct::Act(Action::CopySnippet { snippet_id: s.id.clone(), card_id: cid.clone(), row_idx: 0 }));
            if s.is_url { mb = mb.item(t(is_zh, "在浏览器中打开链接", "Open link"), CtxAct::Url(s.text.clone())); }
            mb = mb.item(if s.pinned { t(is_zh, "取消加星锁定", "Unstar snippet") } else { t(is_zh, "加星锁定（免自动清除）", "Star & keep") }, CtxAct::Act(Action::TogglePinSnippet(s.id.clone())))
                .item(t(is_zh, "固定为便签", "Pin as sticky note"), CtxAct::Act(Action::PinSnippetToMemo(s.id.clone())))
                .item(t(is_zh, "删除此条", "Delete snippet"), CtxAct::Act(Action::RemoveSnippet(s.id.clone()))).sep();
        }
        mb = mb.item(t(is_zh, "清空此页剪贴文本", "Clear this clipboard card"), CtxAct::Act(Action::DiscardCard { card_id: cid, force_memo: false }))
            .item(t(is_zh, "清空所有剪贴文本", "Clear all clipboard text"), CtxAct::Act(Action::ClearAllSnippets));
    } else if let Some(s) = card.as_shot() {
        let in_inbox = is_in_inbox(&s.path, &get_inbox_dir());
        mb = mb.item(t(is_zh, "复制", "Copy"), CtxAct::Act(Action::CopyShot(cid.clone())))
            .item(t(is_zh, "识别图中文字 (OCR)", "Extract Text (OCR)"), CtxAct::Act(Action::OcrShot { card_id: cid.clone(), path: s.path.clone() }))
            .item(t(is_zh, "快速预览 (Quick Look)", "Quick Look"), CtxAct::Act(Action::OpenQuickLook(cid.clone())))
            .item(if s.pinned_desktop { t(is_zh, "取消桌面贴图", "Unpin from desktop") } else { t(is_zh, "贴到桌面", "Pin to desktop") }, CtxAct::Act(Action::TogglePinShot(cid.clone())))
            .item(if s.starred { t(is_zh, "取消长期保留", "Unstar & expire normally") } else { t(is_zh, "长期保留（免自动清除）", "Star & keep forever") }, CtxAct::Act(Action::ToggleStarShot(cid.clone())))
            .item(t(is_zh, "打开", "Open"), CtxAct::File(s.path.clone()))
            .item(t(is_zh, "编辑 / 标记", "Markup / Edit"), CtxAct::Act(Action::MarkupCard(cid.clone())))
            .item(t(is_zh, "在文件资源管理器中显示", "Show in File Explorer"), CtxAct::Explore(s.path.clone()));
        if in_inbox { mb = mb.item(t(is_zh, "保存到桌面", "Save to Desktop"), CtxAct::Act(Action::SaveShotToDesktop(cid.clone()))); }
        mb = mb.sep();
        if in_inbox { mb = mb.item(t(is_zh, "删除", "Delete"), CtxAct::Act(Action::DiscardCard { card_id: cid, force_memo: false })); }
        else { mb = mb.item(t(is_zh, "取下", "Take down"), CtxAct::Act(Action::DiscardCard { card_id: cid.clone(), force_memo: false })).item(t(is_zh, "移至回收站", "Move to Trash"), CtxAct::Act(Action::TrashExternalShot(cid))); }
    } else { return None; }
    let mut pt = POINT::default();
    unsafe { let _ = GetCursorPos(&mut pt); }
    Some((mb, pt))
}

enum CtxAct { OpenMemo(String), Act(Action), Url(String), File(PathBuf), Explore(PathBuf) }

fn handle_context_menu(core_cell: &RefCell<AppCore>, hwnd: HWND, lparam: LPARAM) {
    let Ok(Some((mb, cursor))) = core_cell.try_borrow().map(|core| {
        if core.panel.menu_open.swap(true, Ordering::AcqRel) { return None; }
        let res = hit_test_in_panel(&core, lparam_to_dip(lparam, core.panel.dpi_scale())).and_then(|h| build_context_menu(&core, &h));
        if res.is_none() { core.panel.menu_open.store(false, Ordering::Release); }
        res
    }) else { return };
    let chosen = mb.track(hwnd, cursor);
    if let Ok(core) = core_cell.try_borrow() { core.panel.menu_open.store(false, Ordering::Release); }
    match chosen {
        Some(CtxAct::OpenMemo(id)) => {
            let anchor = core_cell.try_borrow().ok().and_then(|c| memo_card_popup_anchor(&c, &id));
            crate::float_win::open_or_focus_memo_window(core_cell, &id, anchor);
        }
        Some(CtxAct::Act(a)) => run_action(core_cell, a),
        Some(CtxAct::Url(u)) => SideEffect::OpenUrl(u).run(core_cell),
        Some(CtxAct::File(p)) => SideEffect::OpenFile(p).run(core_cell),
        Some(CtxAct::Explore(p)) => SideEffect::RevealInExplorer(p).run(core_cell),
        None => {}
    }
}

unsafe fn client_dip(hwnd: HWND, lp: LPARAM, scale: f32) -> Pt {
    let mut pt = lparam_pt(lp);
    let _ = ScreenToClient(hwnd, &mut pt);
    Pt::new(pt.x as f32 / scale, pt.y as f32 / scale)
}

pub unsafe extern "system" fn panel_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_CREATE { stash_create_userdata(hwnd, lparam); return LRESULT(0); }
    let Some(core_cell) = get_userdata::<RefCell<AppCore>>(hwnd) else { return DefWindowProcW(hwnd, msg, wparam, lparam); };
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => {
            let hit = core_cell.try_borrow().is_ok_and(|core| hit_test_in_panel(&core, client_dip(hwnd, lparam, core.panel.dpi_scale())).is_some());
            LRESULT(if hit { HTCLIENT as isize } else { HTTRANSPARENT as isize })
        }
        WM_SETCURSOR => {
            let interactive = core_cell.try_borrow().is_ok_and(|c| c.panel.hovered_part.is_some());
            if let Ok(hc) = LoadCursorW(None, if interactive { IDC_HAND } else { IDC_ARROW }) { SetCursor(hc); }
            LRESULT(1)
        }
        WM_MOUSEMOVE => { handle_mouse_move(core_cell, hwnd, lparam); LRESULT(0) }
        WM_MOUSELEAVE => {
            if let Ok(mut core) = core_cell.try_borrow_mut() { core.panel.tracking_leave = false; if clear_hover_state(&mut core) { sync_and_render(&mut core); } }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => { handle_left_down(core_cell, hwnd, lparam); LRESULT(0) }
        WM_LBUTTONUP => { handle_left_up(core_cell, hwnd); LRESULT(0) }
        WM_MBUTTONUP => {
            if let Some(id) = core_cell.try_borrow().ok().and_then(|c| hit_test_in_panel(&c, lparam_to_dip(lparam, c.panel.dpi_scale())).and_then(|h| h.card_id)) { run_action(core_cell, Action::OpenQuickLook(id)); }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let _ = KillTimer(hwnd, ID_TIMER_LONG_PRESS);
            let se = core_cell.try_borrow_mut().ok().and_then(|mut core| {
                (core.panel.press_down_pos, core.panel.press_item_id, core.panel.press_row_idx) = (None, None, None);
                let hit = hit_test_in_panel(&core, lparam_to_dip(lparam, core.panel.dpi_scale())).filter(|h| h.part == HitPart::Card)?;
                let card = core.state.find_card(&hit.card_id?)?;
                if let Some(clip) = card.as_clip() { hit.row_idx.and_then(|ri| core.state.page_snippets(clip.page_index).get(ri).copied()).filter(|s| s.is_url).map(|s| SideEffect::OpenUrl(s.text.clone())) }
                else { card.as_shot().filter(|s| s.path.exists()).map(|s| SideEffect::OpenFile(s.path.clone())) }
            });
            if let Some(s) = se { s.run(core_cell); }
            LRESULT(0)
        }
        WM_RBUTTONUP => { handle_context_menu(core_cell, hwnd, lparam); LRESULT(0) }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32;
            if delta != 0.0 {
                if let Ok(mut core) = core_cell.try_borrow_mut() {
                    let dip = client_dip(hwnd, lparam, core.panel.dpi_scale());
                    let mut scrolled_clip = false;
                    if msg == WM_MOUSEWHEEL {
                        if let Some(cid) = hit_test_in_panel(&core, dip).and_then(|h| h.card_id) {
                            let plen = core.state.find_card(&cid).and_then(|c| c.as_clip()).map(|d| core.state.page_snippets(d.page_index).len()).unwrap_or(0);
                            if let Some(c) = core.state.find_card_mut(&cid) {
                                let ch = c.card_h;
                                if let Some(cl) = c.as_clip_mut() {
                                    let max_s = cl.max_scroll_y(plen, ch);
                                    if max_s > 0.0 { cl.target_scroll_y = (cl.target_scroll_y - delta * 0.45).clamp(0.0, max_s); scrolled_clip = true; }
                                }
                            }
                        }
                    }
                    if !scrolled_clip { core.panel.target_scroll_x += delta * 1.05; clamp_panel_scroll(&mut core); }
                    ensure_anim_running(&mut core.panel);
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            match wparam.0 {
                ID_TIMER_ANIM => if let Ok(mut c) = core_cell.try_borrow_mut() { on_anim_tick(&mut c); },
                ID_TIMER_HOVER => if let Ok(mut c) = core_cell.try_borrow_mut() { on_hover_tick(&mut c); },
                ID_TIMER_GUST => if let Ok(mut c) = core_cell.try_borrow_mut() {
                    c.panel.gust_scheduled = false;
                    if c.panel.is_revealed && c.state.dragging_id.is_none() && c.state.live_count() > 0 {
                        let s = rand_range_f32(1.8, 3.4);
                        for card in c.state.visible_cards_mut().into_iter().filter(|card| !card.anim.falling) {
                            card.anim.nudge(s + rand_range_f32(-0.35, 0.35));
                        }
                        ensure_anim_running(&mut c.panel);
                    }
                    schedule_gust_if_revealed(&mut c.panel);
                },
                ID_TIMER_LONG_PRESS => {
                    let _ = KillTimer(hwnd, ID_TIMER_LONG_PRESS);
                    if let Some(id) = core_cell.try_borrow_mut().ok().and_then(|mut c| {
                        let pid = c.panel.press_item_id.take()?;
                        (c.panel.did_long_press, c.panel.press_down_pos, c.panel.press_row_idx) = (true, None, None);
                        if let Some(card) = c.state.find_card_mut(&pid) { card.anim.pressed = false; }
                        render_and_present(&mut c);
                        Some(pid)
                    }) { run_action(core_cell, Action::MarkupCard(id)); }
                }
                ID_TIMER_STARTUP_PEEK => if let Ok(mut c) = core_cell.try_borrow_mut() {
                    let _ = KillTimer(hwnd, ID_TIMER_STARTUP_PEEK);
                    if c.state.live_count() > 0 { reveal_panel(&mut c, false, 2.5); }
                },
                _ => {}
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
