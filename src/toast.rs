use std::cell::RefCell;
use std::time::Instant;

use windows::core::w;
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{ID2D1Factory, ID2D1StrokeStyle};
use windows::Win32::Graphics::DirectWrite::{IDWriteFactory, IDWriteTextFormat};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, KillTimer, LoadCursorW, SetCursor, SetTimer, SetWindowPos,
    ShowWindow, HWND_TOPMOST, IDC_HAND, MA_NOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, WM_CREATE, WM_LBUTTONDOWN, WM_MOUSEACTIVATE,
    WM_MOUSEMOVE, WM_SETCURSOR, WM_TIMER, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use crate::app::{run_action, Action, AppCore};
use crate::draw::{draw_icon, DrawCtx, Icon, TextFormats};
use crate::i18n::t;
use crate::layout::{Pt, Rect};
use crate::model::{Rgba, UiTheme};
use crate::panel::reveal_panel;
use crate::win::{
    cursor_monitor, get_userdata, lparam_pt, register_class, stash_create_userdata, to_wide,
    track_mouse_leave, GlassBacker, LayeredSurface, MonitorInfo, SlideAnim, SlideMode,
};

const WM_MOUSELEAVE: u32 = 0x02A3;
pub const ID_TOAST_ANIM: usize = 101;
pub const ID_TOAST_HOLD: usize = 102;
pub const ID_TOAST_EXPAND: usize = 103;
const TOAST_WIN_H: f32 = 44.0;
const TOAST_PILL_H: f32 = 28.0;
const TOAST_VISIBLE_Y: f32 = 6.0;

#[derive(Debug, Clone)]
pub enum ToastKind {
    Saved(String),
    Info { title: String, detail: String, is_error: bool },
    Undo { label: String },
}

pub struct ToastState {
    pub hwnd: HWND, pub backer: Option<GlassBacker>, pub mon: MonitorInfo, pub win_w_dip: f32, pub pill_w_dip: f32,
    pub visible: bool, pub anim: SlideAnim, pub anim_running: bool,
    pub hovered: bool, pub hover_undo: bool, pub tracking_leave: bool, pub expand_armed: bool,
    pub kind: Option<ToastKind>, pub undo_btn_rect: Rect, pub surface: Option<LayeredSurface>,
}

unsafe fn measure_w(dw: &IDWriteFactory, s: &str, fmt: &IDWriteTextFormat, max_w: f32) -> f32 {
    dw.CreateTextLayout(&to_wide(s), fmt, max_w, TOAST_PILL_H).ok().and_then(|tl| {
        let mut m = Default::default();
        tl.GetMetrics(&mut m).ok().map(|_| m.widthIncludingTrailingWhitespace)
    }).unwrap_or(0.0)
}

impl ToastState {
    pub fn new() -> Self {
        Self {
            hwnd: HWND::default(), backer: None, mon: MonitorInfo::default(), win_w_dip: 240.0, pill_w_dip: 224.0,
            visible: false, anim: SlideAnim::new(-TOAST_WIN_H, 0.18), anim_running: false,
            hovered: false, hover_undo: false, tracking_leave: false, expand_armed: false,
            kind: None, undo_btn_rect: Rect::default(), surface: None,
        }
    }
    pub fn window_pixel_size(&self) -> (i32, i32) {
        let s = self.mon.scale();
        ((self.win_w_dip * s).round().max(1.0) as i32, (TOAST_WIN_H * s).round().max(1.0) as i32)
    }
    pub fn window_pixel_pos(&self) -> (i32, i32) {
        let (w_px, _) = self.window_pixel_size();
        (self.mon.monitor.left + ((self.mon.monitor.right - self.mon.monitor.left) - w_px) / 2, self.mon.monitor.top + (self.anim.offset_y * self.mon.scale()).round() as i32)
    }
    pub fn place_on_cursor_monitor(&mut self) { self.mon = cursor_monitor(); }

    pub fn render_current(&mut self, d2d: &ID2D1Factory, dwrite: &IDWriteFactory, round_cap: &ID2D1StrokeStyle, formats: &TextFormats, dark: bool, is_zh: bool) -> windows::core::Result<()> {
        let Some(kind) = self.kind.clone() else { return Ok(()) };
        let theme = UiTheme::for_dark(dark);
        let (label_str, detail_str, is_undo, badge_c, icon) = match &kind {
            ToastKind::Saved(raw) => (t(is_zh, "已收录", "Saved").to_string(), raw.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect(), false, theme.copied_fg, Icon::Check),
            ToastKind::Info { title, detail, is_error } => (title.clone(), detail.chars().take(60).collect(), false, if *is_error { Rgba::rgb(220, 50, 50) } else { theme.capsule_accent }, if *is_error { Icon::Close } else { Icon::Ocr }),
            ToastKind::Undo { label } => (label.clone(), String::new(), true, Rgba::rgb(234, 88, 12), Icon::Undo),
        };
        let (lw, dw, pw, uw) = unsafe {(
            measure_w(dwrite, &label_str, &formats.capsule, 160.0).max(20.0),
            if detail_str.is_empty() { 0.0 } else { measure_w(dwrite, "·", &formats.capsule, 30.0) },
            if detail_str.is_empty() { 0.0 } else { measure_w(dwrite, &detail_str, &formats.row, 180.0).min(180.0) },
            if is_undo { measure_w(dwrite, t(is_zh, "撤销", "Undo"), &formats.capsule, 80.0) + 18.0 } else { 0.0 },
        )};
        let (lpad, bsz, gap_b, gap_d, rpad) = (9.0, 16.0, 6.0, 5.0, if is_undo { 8.0 } else { 12.0 });
        let mut cw = lpad + bsz + gap_b + lw + rpad;
        if pw > 0.5 { cw += gap_d + dw + gap_d + pw; }
        if is_undo { cw += 10.0 + uw; }
        self.pill_w_dip = cw.clamp(136.0, 360.0);
        self.win_w_dip = self.pill_w_dip + 16.0;
        let (w_px, h_px) = self.window_pixel_size();
        LayeredSurface::ensure(&mut self.surface, d2d, w_px, h_px, self.mon.dpi)?;
        let Some(surf) = self.surface.as_ref() else { return Ok(()) };

        unsafe {
            let ctx = DrawCtx { d2d, dwrite, rt: &surf.rt, solid: &surf.solid, round_cap, formats, theme };
            ctx.rt.BeginDraw();
            ctx.rt.SetTransform(&Matrix3x2::identity());
            ctx.rt.Clear(Some(&D2D1_COLOR_F::default()));
            let (px0, py0) = (8.0, 4.0);
            let pill_r = Rect::from_xywh(px0, py0, self.pill_w_dip, TOAST_PILL_H);
            ctx.draw_capsule_shell(pill_r, self.hovered, 1.0);
            let (bcx, bcy) = (px0 + lpad + bsz * 0.5, py0 + TOAST_PILL_H * 0.5);
            ctx.fill_ellipse(bcx, bcy, bsz * 0.5, bsz * 0.5, badge_c.with_alpha(36));
            draw_icon(&ctx, icon, bcx, bcy, 9.0, badge_c);

            let mut cx = px0 + lpad + bsz + gap_b;
            ctx.draw_text(&label_str, &formats.capsule, Rect::from_xywh(cx, py0, lw + 2.0, TOAST_PILL_H), badge_c, false);
            cx += lw + gap_d;
            if pw > 0.5 {
                ctx.draw_text("·", &formats.capsule, Rect::from_xywh(cx, py0, dw + 2.0, TOAST_PILL_H), theme.capsule_subtext, false);
                cx += dw + gap_d;
                ctx.draw_text(&detail_str, &formats.row, Rect::from_xywh(cx, py0, (pill_r.right - rpad - cx).max(20.0), TOAST_PILL_H), theme.capsule_text, true);
            }
            if is_undo {
                let ur = Rect::from_xywh(pill_r.right - rpad - uw, py0 + 3.5, uw, TOAST_PILL_H - 7.0);
                self.undo_btn_rect = ur;
                ctx.fill_rrect(ur, ur.height() * 0.5, if self.hover_undo { theme.capsule_accent } else { theme.capsule_accent_bg });
                ctx.draw_text(t(is_zh, "撤销", "Undo"), &formats.btn, ur, if self.hover_undo { Rgba::rgb(255, 255, 255) } else { theme.capsule_accent }, false);
            } else { self.undo_btn_rect = Rect::default(); }
            ctx.rt.EndDraw(None, None)?;
        }
        Ok(())
    }
}

pub fn register_and_create_toast(core_ptr: *const RefCell<AppCore>) -> windows::core::Result<HWND> {
    unsafe {
        let cls = w!("ClipLineToastClass");
        let hinst = register_class(cls, Some(toast_wnd_proc), IDC_HAND, Default::default(), false)?;
        CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED, cls, w!("ClipLineToast"), WS_POPUP, 0, -(TOAST_WIN_H as i32), 240, TOAST_WIN_H as i32, None, None, hinst, Some(core_ptr as *const _))
    }
}

fn set_anim(toast: &mut ToastState, on: bool) {
    if toast.hwnd.0.is_null() || toast.anim_running == on { return; }
    toast.anim_running = on;
    unsafe { if on { SetTimer(toast.hwnd, ID_TOAST_ANIM, 16, None); } else { let _ = KillTimer(toast.hwnd, ID_TOAST_ANIM); } }
}

pub fn sync_toast_backer(core: &mut AppCore) {
    let (x, y) = core.toast.window_pixel_pos();
    let s = core.toast.mon.scale();
    let rect = [
        x + (8.0 * s).round() as i32,
        y + (4.0 * s).round() as i32,
        (core.toast.pill_w_dip * s).round() as i32,
        (TOAST_PILL_H * s).round() as i32,
    ];
    let (glass, dark, excl, owner, vis) = (core.config.data.glass, core.is_dark_theme(), core.config.data.exclude_capture, core.toast.hwnd, core.toast.visible);
    GlassBacker::sync_slot(&mut core.toast.backer, owner, glass, rect, (TOAST_PILL_H * 0.5) * s, dark, vis, true, excl);
}

fn render_and_present_toast(core: &mut AppCore) -> bool {
    let (dark, is_zh) = (core.is_dark_theme(), core.config.is_zh());
    if core.toast.render_current(&core.renderer.d2d_factory, &core.renderer.dwrite_factory, &core.renderer.round_cap_style, &core.renderer.formats, dark, is_zh).is_err() {
        return false;
    }
    let (x, y) = core.toast.window_pixel_pos();
    if let Some(s) = &core.toast.surface { s.present(core.toast.hwnd, x, y); }
    sync_toast_backer(core);
    true
}

pub fn show_toast(core: &mut AppCore, kind: ToastKind, hold_ms: u32) {
    if core.toast.hwnd.0.is_null() { return; }
    core.toast.place_on_cursor_monitor();
    core.toast.kind = Some(kind);
    let was_vis = core.toast.visible;
    if !was_vis { core.toast.anim.offset_y = -TOAST_WIN_H; }
    if !render_and_present_toast(core) { return; }
    core.toast.visible = true;
    unsafe {
        let _ = ShowWindow(core.toast.hwnd, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(core.toast.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let _ = KillTimer(core.toast.hwnd, ID_TOAST_HOLD);
    }
    sync_toast_backer(core);
    if was_vis && core.toast.anim.mode == SlideMode::Idle && (core.toast.anim.offset_y - TOAST_VISIBLE_Y).abs() < 0.5 {
        unsafe { SetTimer(core.toast.hwnd, ID_TOAST_HOLD, hold_ms, None); }
    } else {
        core.toast.anim.start_to(SlideMode::SlidingIn, TOAST_VISIBLE_Y);
        set_anim(&mut core.toast, true);
    }
}

pub fn dismiss_toast(core: &mut AppCore) {
    if core.toast.hwnd.0.is_null() { return; }
    set_anim(&mut core.toast, false);
    if let Some(b) = core.toast.backer.as_mut() { b.hide(); }
    unsafe { let _ = (KillTimer(core.toast.hwnd, ID_TOAST_HOLD), KillTimer(core.toast.hwnd, ID_TOAST_EXPAND), ShowWindow(core.toast.hwnd, SW_HIDE)); }
    (core.toast.visible, core.toast.hovered, core.toast.hover_undo, core.toast.tracking_leave, core.toast.expand_armed) = (false, false, false, false, false);
    (core.toast.anim.mode, core.toast.anim.offset_y) = (SlideMode::Idle, -TOAST_WIN_H);
    (core.toast.kind, core.toast.surface) = (None, None);
}

fn rerender_toast_if_visible(core: &mut AppCore) {
    if core.toast.visible { render_and_present_toast(core); }
}

#[inline] fn toast_pt(lp: LPARAM, s: f32) -> Pt { let p = lparam_pt(lp); Pt::new(p.x as f32 / s, p.y as f32 / s) }

pub unsafe extern "system" fn toast_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_CREATE { stash_create_userdata(hwnd, lparam); return LRESULT(0); }
    let Some(core_cell) = get_userdata::<RefCell<AppCore>>(hwnd) else { return DefWindowProcW(hwnd, msg, wparam, lparam); };
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => { if let Ok(hc) = LoadCursorW(None, IDC_HAND) { SetCursor(hc); } LRESULT(1) }
        WM_MOUSEMOVE => {
            if let Ok(mut core) = core_cell.try_borrow_mut() {
                if !core.toast.tracking_leave { track_mouse_leave(hwnd); core.toast.tracking_leave = true; }
                let h_undo = core.toast.undo_btn_rect.contains(toast_pt(lparam, core.toast.mon.scale()));
                let changed = !core.toast.hovered || core.toast.hover_undo != h_undo;
                if !core.toast.hovered { core.toast.hovered = true; let _ = KillTimer(hwnd, ID_TOAST_HOLD); }
                core.toast.hover_undo = h_undo;
                if matches!(core.toast.kind, Some(ToastKind::Saved(_))) && !core.toast.expand_armed {
                    core.toast.expand_armed = true; SetTimer(hwnd, ID_TOAST_EXPAND, 180, None);
                }
                if changed { rerender_toast_if_visible(&mut core); }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut core) = core_cell.try_borrow_mut() {
                core.toast.tracking_leave = false;
                let changed = core.toast.hovered || core.toast.hover_undo;
                (core.toast.hovered, core.toast.hover_undo, core.toast.expand_armed) = (false, false, false);
                let _ = KillTimer(hwnd, ID_TOAST_EXPAND);
                if changed { rerender_toast_if_visible(&mut core); }
                if core.toast.visible && core.toast.anim.mode == SlideMode::Idle {
                    SetTimer(hwnd, ID_TOAST_HOLD, if matches!(core.toast.kind, Some(ToastKind::Undo { .. })) { 4000 } else { 1500 }, None);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let undo_click = core_cell.try_borrow().is_ok_and(|c| c.toast.undo_btn_rect.contains(toast_pt(lparam, c.toast.mon.scale())));
            if undo_click { run_action(core_cell, Action::RestoreUndo); }
            else if let Ok(mut core) = core_cell.try_borrow_mut() { dismiss_toast(&mut core); reveal_panel(&mut core, false, 0.0); }
            LRESULT(0)
        }
        WM_TIMER => {
            if let Ok(mut core) = core_cell.try_borrow_mut() {
                match wparam.0 {
                    ID_TOAST_ANIM => {
                        let done = core.toast.anim.tick(Instant::now());
                        let (x, y) = core.toast.window_pixel_pos();
                        LayeredSurface::move_window(hwnd, x, y);
                        sync_toast_backer(&mut core);
                        if let Some(mode) = done {
                            set_anim(&mut core.toast, false);
                            if mode == SlideMode::SlidingIn && !core.toast.hovered {
                                SetTimer(hwnd, ID_TOAST_HOLD, if matches!(core.toast.kind, Some(ToastKind::Undo { .. })) { 4500 } else { 1500 }, None);
                            } else if mode == SlideMode::SlidingOut { dismiss_toast(&mut core); }
                        }
                    }
                    ID_TOAST_HOLD => {
                        let _ = KillTimer(hwnd, ID_TOAST_HOLD);
                        if !core.toast.hovered && core.toast.visible { core.toast.anim.start_to(SlideMode::SlidingOut, -TOAST_WIN_H); set_anim(&mut core.toast, true); }
                    }
                    ID_TOAST_EXPAND => {
                        let _ = KillTimer(hwnd, ID_TOAST_EXPAND);
                        if core.toast.hovered && matches!(core.toast.kind, Some(ToastKind::Saved(_))) { dismiss_toast(&mut core); reveal_panel(&mut core, false, 0.0); }
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::imaging::encode_bgra_buffer_to_png;
    use crate::render::Renderer;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, GetWindowRect};

    #[test]
    fn toast_window_move_updates_rect() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let hinst = GetModuleHandleW(None).unwrap();
            let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED, w!("STATIC"), w!("ClipLineToastMoveTest"), WS_POPUP, 0, -44, 220, 44, None, None, hinst, None).unwrap();
            let renderer = Renderer::new().unwrap();
            let mut toast = ToastState::new();
            toast.kind = Some(ToastKind::Saved("测试收录文本".into()));
            toast.render_current(&renderer.d2d_factory, &renderer.dwrite_factory, &renderer.round_cap_style, &renderer.formats, false, true).unwrap();
            toast.surface.as_ref().unwrap().present(hwnd, 500, -44);
            LayeredSurface::move_window(hwnd, 500, 6);
            let mut r2 = Default::default();
            GetWindowRect(hwnd, &mut r2).unwrap();
            assert_eq!(r2.top, 6);
            let _ = DestroyWindow(hwnd);
            CoUninitialize();
        }
    }

    #[test]
    #[ignore]
    fn visual_smoke_toast() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let renderer = Renderer::new().unwrap();
        let mut toast = ToastState::new();
        toast.mon.dpi = 192.0;
        let samples = [
            (ToastKind::Saved("短文本".into()), false, false),
            (ToastKind::Undo { label: "已删除截图".into() }, true, true),
            (ToastKind::Saved("会议纪要：ClipLine v3.0 验收 🎉".into()), true, false),
        ];
        let mut rows = Vec::new();
        for (kind, hov, dark) in samples {
            (toast.kind, toast.hovered, toast.hover_undo) = (Some(kind), hov, hov);
            toast.render_current(&renderer.d2d_factory, &renderer.dwrite_factory, &renderer.round_cap_style, &renderer.formats, dark, true).unwrap();
            let (sw, sh, buf) = toast.surface.as_ref().unwrap().copy_pbgra();
            rows.push((sw, sh, buf, dark));
        }
        let (cw, rh) = (780u32, 104u32);
        let mut out = vec![0u8; (cw * rh * rows.len() as u32 * 4) as usize];
        for (ri, (sw, sh, sbuf, dark)) in rows.iter().enumerate() {
            let (yo, xo) = (ri as u32 * rh + (rh - sh) / 2, (cw - sw) / 2);
            let (bgr, bgg, bgb) = if *dark { (30.0/255.0, 38.0/255.0, 48.0/255.0) } else { (208.0/255.0, 218.0/255.0, 226.0/255.0) };
            for px in out[ri * cw as usize * rh as usize * 4..(ri + 1) * cw as usize * rh as usize * 4].chunks_exact_mut(4) {
                px.copy_from_slice(&[(bgb * 255.0) as u8, (bgg * 255.0) as u8, (bgr * 255.0) as u8, 255]);
            }
            for y in 0..*sh {
                for x in 0..*sw {
                    let (si, di) = (((y * sw + x) * 4) as usize, (((yo + y) * cw + xo + x) * 4) as usize);
                    let a = sbuf[si + 3] as f32 / 255.0;
                    out[di] = ((sbuf[si] as f32 / 255.0 + bgb * (1.0 - a)) * 255.0).clamp(0.0, 255.0) as u8;
                    out[di + 1] = ((sbuf[si + 1] as f32 / 255.0 + bgg * (1.0 - a)) * 255.0).clamp(0.0, 255.0) as u8;
                    out[di + 2] = ((sbuf[si + 2] as f32 / 255.0 + bgr * (1.0 - a)) * 255.0).clamp(0.0, 255.0) as u8;
                }
            }
        }
        std::fs::write(std::env::temp_dir().join("clipline_toast_preview.png"), encode_bgra_buffer_to_png(cw, rh * rows.len() as u32, &out).unwrap()).unwrap();
        unsafe { CoUninitialize(); }
    }
}
