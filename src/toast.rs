use std::cell::RefCell;
use std::time::Instant;

use windows::core::w;
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, ID2D1Factory, ID2D1SolidColorBrush, ID2D1StrokeStyle,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteTextFormat, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetMonitorInfoW,
    MonitorFromPoint, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetCursorPos, GetWindowLongPtrW, KillTimer, LoadCursorW,
    RegisterClassExW, SetCursor, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    UpdateLayeredWindow, GWLP_USERDATA, HWND_TOPMOST, IDC_HAND, MA_NOACTIVATE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_CREATE,
    WM_LBUTTONDOWN, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_SETCURSOR, WM_TIMER, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::app::AppCore;
use crate::icons;
use crate::panel::{reveal_panel, SlideMode};

const WM_MOUSELEAVE: u32 = 0x02A3;

pub(crate) const ID_TOAST_ANIM: usize = 101;
pub(crate) const ID_TOAST_HOLD: usize = 102;
pub(crate) const ID_TOAST_EXPAND: usize = 103;

const TOAST_WIN_H: f32 = 44.0;
const TOAST_PILL_H: f32 = 28.0;
const TOAST_PILL_TOP: f32 = 4.0;
const TOAST_SHADOW_PAD_X: f32 = 8.0;
const TOAST_VISIBLE_Y: f32 = 6.0;
const TOAST_SLIDE_SECS: f32 = 0.18;
const TOAST_HOLD_MS: u32 = 1500;
const TOAST_EXPAND_HOVER_MS: u32 = 180;

#[inline]
fn col(r: u8, g: u8, b: u8, a: u8) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: a as f32 / 255.0,
    }
}

#[inline]
fn pt2(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { x, y }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub struct ToastFormats {
    pub label: IDWriteTextFormat,
    pub preview: IDWriteTextFormat,
}

impl ToastFormats {
    pub fn new(dwrite: &IDWriteFactory) -> windows::core::Result<Self> {
        unsafe {
            let make_fmt = |pt: f32,
                            weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
                            ellipsis: bool|
             -> windows::core::Result<IDWriteTextFormat> {
                let fmt = dwrite.CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    pt * 96.0 / 72.0,
                    w!("zh-CN"),
                )?;
                fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
                fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                if ellipsis {
                    let sign = dwrite.CreateEllipsisTrimmingSign(&fmt)?;
                    fmt.SetTrimming(
                        &DWRITE_TRIMMING {
                            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                            delimiter: 0,
                            delimiterCount: 0,
                        },
                        &sign,
                    )?;
                }
                Ok(fmt)
            };

            Ok(Self {
                label: make_fmt(8.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, false)?,
                preview: make_fmt(8.0, DWRITE_FONT_WEIGHT_NORMAL, true)?,
            })
        }
    }
}

pub struct ToastSurface {
    pub width_px: i32,
    pub height_px: i32,
    pub dpi: f32,
    pub mem_dc: HDC,
    pub dib: HBITMAP,
    pub old_bmp: HGDIOBJ,
    #[allow(dead_code)]
    pub bits: *mut u8,
    pub rt: ID2D1DCRenderTarget,
    pub solid: ID2D1SolidColorBrush,
}

impl Drop for ToastSurface {
    fn drop(&mut self) {
        unsafe {
            if !self.mem_dc.is_invalid() && !self.old_bmp.is_invalid() {
                SelectObject(self.mem_dc, self.old_bmp);
            }
            if !self.dib.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(self.dib.0));
            }
            if !self.mem_dc.is_invalid() {
                let _ = DeleteDC(self.mem_dc);
            }
        }
    }
}

pub struct ToastState {
    pub hwnd: HWND,
    pub monitor_rect: RECT,
    pub dpi: f32,
    pub win_w_dip: f32,
    pub pill_w_dip: f32,
    pub offset_y: f32,
    pub visible: bool,
    pub slide_mode: SlideMode,
    pub slide_start_offset: f32,
    pub slide_target_offset: f32,
    pub slide_start_time: Instant,
    pub anim_running: bool,
    pub hovered: bool,
    pub tracking_leave: bool,
    pub expand_armed: bool,
    pub formats: ToastFormats,
    pub surface: Option<ToastSurface>,
}

impl ToastState {
    pub fn new(dwrite: &IDWriteFactory) -> windows::core::Result<Self> {
        Ok(Self {
            hwnd: HWND::default(),
            monitor_rect: RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            dpi: 96.0,
            win_w_dip: 240.0,
            pill_w_dip: 224.0,
            offset_y: -TOAST_WIN_H,
            visible: false,
            slide_mode: SlideMode::Idle,
            slide_start_offset: -TOAST_WIN_H,
            slide_target_offset: -TOAST_WIN_H,
            slide_start_time: Instant::now(),
            anim_running: false,
            hovered: false,
            tracking_leave: false,
            expand_armed: false,
            formats: ToastFormats::new(dwrite)?,
            surface: None,
        })
    }

    pub fn dpi_scale(&self) -> f32 {
        (self.dpi / 96.0).max(1.0)
    }

    pub fn window_pixel_size(&self) -> (i32, i32) {
        let s = self.dpi_scale();
        (
            (self.win_w_dip * s).round().max(1.0) as i32,
            (TOAST_WIN_H * s).round().max(1.0) as i32,
        )
    }

    pub fn window_pixel_pos(&self) -> (i32, i32) {
        let s = self.dpi_scale();
        let (w_px, _) = self.window_pixel_size();
        let mon_w = self.monitor_rect.right - self.monitor_rect.left;
        let x = self.monitor_rect.left + (mon_w - w_px) / 2;
        let y = self.monitor_rect.top + (self.offset_y * s).round() as i32;
        (x, y)
    }

    pub fn place_on_cursor_monitor(&mut self) {
        let mut pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
            let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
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
        }
    }

    pub fn ensure_surface(
        &mut self,
        d2d: &ID2D1Factory,
        width_px: i32,
        height_px: i32,
        dpi: f32,
    ) -> windows::core::Result<()> {
        let w = width_px.max(1);
        let h = height_px.max(1);
        if let Some(s) = &mut self.surface {
            if s.width_px == w && s.height_px == h {
                if (s.dpi - dpi).abs() > 0.1 {
                    unsafe {
                        s.rt.SetDpi(dpi, dpi);
                    }
                    s.dpi = dpi;
                }
                return Ok(());
            }
        }
        self.surface = None;

        unsafe {
            let mem_dc = CreateCompatibleDC(None);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let dib = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let old_bmp = SelectObject(mem_dc, HGDIOBJ(dib.0));

            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi,
                dpiY: dpi,
                ..Default::default()
            };
            let rt = d2d.CreateDCRenderTarget(&rt_props)?;
            rt.BindDC(
                mem_dc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: h,
                },
            )?;
            rt.SetDpi(dpi, dpi);
            rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            let solid = rt.CreateSolidColorBrush(&col(0, 0, 0, 255), None)?;
            self.surface = Some(ToastSurface {
                width_px: w,
                height_px: h,
                dpi,
                mem_dc,
                dib,
                old_bmp,
                bits: bits as *mut u8,
                rt,
                solid,
            });
            Ok(())
        }
    }

    pub fn release_surface(&mut self) {
        self.surface = None;
    }

    pub fn render_preview(
        &mut self,
        d2d: &ID2D1Factory,
        dwrite: &IDWriteFactory,
        round_cap: &ID2D1StrokeStyle,
        raw_text: &str,
        is_zh: bool,
    ) -> windows::core::Result<()> {
        let label_str = if is_zh { "已收录" } else { "Saved" };
        let clean_preview: String = raw_text.split_whitespace().collect::<Vec<_>>().join(" ");
        let preview_str: String = clean_preview.chars().take(60).collect();

        let (label_w, dot_w, preview_w) = unsafe {
            let mut lw = 38.0_f32;
            let mut dw = 6.0_f32;
            let mut pw = 0.0_f32;

            let wl = to_wide(label_str);
            if let Ok(tl) = dwrite.CreateTextLayout(&wl, &self.formats.label, 120.0, TOAST_PILL_H) {
                let mut m = Default::default();
                if tl.GetMetrics(&mut m).is_ok() {
                    lw = m.widthIncludingTrailingWhitespace;
                }
            }
            let wd = to_wide("·");
            if let Ok(tl) = dwrite.CreateTextLayout(&wd, &self.formats.label, 40.0, TOAST_PILL_H) {
                let mut m = Default::default();
                if tl.GetMetrics(&mut m).is_ok() {
                    dw = m.widthIncludingTrailingWhitespace;
                }
            }
            if !preview_str.is_empty() {
                let wp = to_wide(&preview_str);
                if let Ok(tl) = dwrite.CreateTextLayout(&wp, &self.formats.preview, 180.0, TOAST_PILL_H) {
                    let mut m = Default::default();
                    if tl.GetMetrics(&mut m).is_ok() {
                        pw = m.widthIncludingTrailingWhitespace.min(180.0);
                    }
                }
            }
            (lw, dw, pw)
        };

        let left_pad = 9.0;
        let badge_sz = 16.0;
        let gap_badge = 6.0;
        let gap_dot = 5.0;
        let right_pad = 12.0;

        let content_w = if preview_w > 0.5 {
            left_pad + badge_sz + gap_badge + label_w + gap_dot + dot_w + gap_dot + preview_w + right_pad
        } else {
            left_pad + badge_sz + gap_badge + label_w + right_pad
        };
        let pill_w = content_w.clamp(136.0, 340.0);
        self.pill_w_dip = pill_w;
        self.win_w_dip = pill_w + TOAST_SHADOW_PAD_X * 2.0;

        let (w_px, h_px) = self.window_pixel_size();
        let dpi = self.dpi;
        self.ensure_surface(d2d, w_px, h_px, dpi)?;

        let Some(surf) = self.surface.as_ref() else {
            return Ok(());
        };

        unsafe {
            let rt = &surf.rt;
            let solid = &surf.solid;
            rt.BeginDraw();
            rt.SetTransform(&Matrix3x2::identity());
            rt.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));

            let px0 = TOAST_SHADOW_PAD_X;
            let py0 = TOAST_PILL_TOP;
            let px1 = px0 + pill_w;
            let py1 = py0 + TOAST_PILL_H;
            let rad = TOAST_PILL_H * 0.5;

            let rr_shadow_amb = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: px0,
                    top: py0 + 3.0,
                    right: px1,
                    bottom: py1 + 3.0,
                },
                radiusX: rad,
                radiusY: rad,
            };
            let rr_shadow_con = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: px0,
                    top: py0 + 1.0,
                    right: px1,
                    bottom: py1 + 1.0,
                },
                radiusX: rad,
                radiusY: rad,
            };
            let rr_pill = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: px0,
                    top: py0,
                    right: px1,
                    bottom: py1,
                },
                radiusX: rad,
                radiusY: rad,
            };

            // Two-pass soft shadow
            solid.SetColor(&col(0, 0, 0, 22));
            rt.FillRoundedRectangle(&rr_shadow_amb, solid);
            solid.SetColor(&col(0, 0, 0, 26));
            rt.FillRoundedRectangle(&rr_shadow_con, solid);

            // Frosted white capsule body + hairline border
            solid.SetColor(&if self.hovered {
                col(248, 251, 255, 254)
            } else {
                col(255, 255, 255, 250)
            });
            rt.FillRoundedRectangle(&rr_pill, solid);

            solid.SetColor(&if self.hovered {
                col(59, 130, 246, 110)
            } else {
                col(15, 23, 42, 24)
            });
            rt.DrawRoundedRectangle(&rr_pill, solid, 0.85, None);

            // Green badge circle + crisp check icon
            let badge_cx = px0 + left_pad + badge_sz * 0.5;
            let badge_cy = py0 + TOAST_PILL_H * 0.5;
            solid.SetColor(&col(34, 197, 94, 34));
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt2(badge_cx, badge_cy),
                    radiusX: badge_sz * 0.5,
                    radiusY: badge_sz * 0.5,
                },
                solid,
            );
            solid.SetColor(&col(22, 130, 58, 255));
            icons::draw_icon_check(rt, solid, round_cap, badge_cx, badge_cy, 9.0, 1.55);

            // Label ("已收录")
            let mut cur_x = px0 + left_pad + badge_sz + gap_badge;
            let label_rect = D2D_RECT_F {
                left: cur_x,
                top: py0,
                right: cur_x + label_w + 2.0,
                bottom: py1,
            };
            solid.SetColor(&col(22, 130, 58, 255));
            rt.DrawText(
                &to_wide(label_str),
                &self.formats.label,
                &label_rect,
                solid,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                Default::default(),
            );
            cur_x += label_w + gap_dot;

            // Separator dot + preview text
            if preview_w > 0.5 {
                let dot_rect = D2D_RECT_F {
                    left: cur_x,
                    top: py0,
                    right: cur_x + dot_w + 2.0,
                    bottom: py1,
                };
                solid.SetColor(&col(148, 163, 184, 255));
                rt.DrawText(
                    &to_wide("·"),
                    &self.formats.label,
                    &dot_rect,
                    solid,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    Default::default(),
                );
                cur_x += dot_w + gap_dot;

                let avail_w = (px1 - right_pad - cur_x).max(20.0);
                let prev_rect = D2D_RECT_F {
                    left: cur_x,
                    top: py0,
                    right: cur_x + avail_w,
                    bottom: py1,
                };
                solid.SetColor(&col(30, 41, 59, 255));
                rt.DrawText(
                    &to_wide(&preview_str),
                    &self.formats.preview,
                    &prev_rect,
                    solid,
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    Default::default(),
                );
            }

            rt.EndDraw(None, None)?;
        }
        Ok(())
    }

    pub fn present_layered(&self, hwnd: HWND, dst_x: i32, dst_y: i32) {
        let Some(surf) = &self.surface else {
            return;
        };
        unsafe {
            let dst_pt = POINT { x: dst_x, y: dst_y };
            let size = SIZE {
                cx: surf.width_px,
                cy: surf.height_px,
            };
            let src_pt = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                hwnd,
                None,
                Some(&dst_pt),
                Some(&size),
                surf.mem_dc,
                Some(&src_pt),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    }

    pub fn move_layered(&self, hwnd: HWND, dst_x: i32, dst_y: i32) {
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                dst_x,
                dst_y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

pub fn register_and_create_toast(core_ptr: *const RefCell<AppCore>) -> windows::core::Result<HWND> {
    unsafe {
        let hinst = GetModuleHandleW(None)?;
        let class_name = w!("ClipLineToastClass");

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(toast_wnd_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_HAND)?,
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
            class_name,
            w!("ClipLineToast"),
            WS_POPUP,
            0,
            -(TOAST_WIN_H as i32),
            240,
            TOAST_WIN_H as i32,
            None,
            None,
            hinst,
            Some(core_ptr as *const std::ffi::c_void),
        )?;
        Ok(hwnd)
    }
}

fn ensure_toast_anim_running(toast: &mut ToastState) {
    if !toast.anim_running && !toast.hwnd.0.is_null() {
        toast.anim_running = true;
        unsafe {
            SetTimer(toast.hwnd, ID_TOAST_ANIM, 16, None);
        }
    }
}

fn stop_toast_anim(toast: &mut ToastState) {
    if toast.anim_running && !toast.hwnd.0.is_null() {
        toast.anim_running = false;
        unsafe {
            let _ = KillTimer(toast.hwnd, ID_TOAST_ANIM);
        }
    }
}

pub fn show_toast(core: &mut AppCore, text: &str) {
    if core.toast.hwnd.0.is_null() {
        return;
    }
    core.toast.place_on_cursor_monitor();
    let is_zh = core.config.is_zh();
    if core
        .toast
        .render_preview(
            &core.renderer.d2d_factory,
            &core.renderer.dwrite_factory,
            &core.renderer.round_cap_style,
            text,
            is_zh,
        )
        .is_err()
    {
        return;
    }

    let was_visible = core.toast.visible;
    if !was_visible {
        core.toast.offset_y = -TOAST_WIN_H;
        core.toast.visible = true;
    }

    let (x, y) = core.toast.window_pixel_pos();
    core.toast.present_layered(core.toast.hwnd, x, y);

    unsafe {
        let _ = ShowWindow(core.toast.hwnd, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(
            core.toast.hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let _ = KillTimer(core.toast.hwnd, ID_TOAST_HOLD);
    }

    if was_visible && core.toast.slide_mode == SlideMode::Idle && (core.toast.offset_y - TOAST_VISIBLE_Y).abs() < 0.5 {
        unsafe {
            SetTimer(core.toast.hwnd, ID_TOAST_HOLD, TOAST_HOLD_MS, None);
        }
    } else {
        core.toast.slide_mode = SlideMode::SlidingIn;
        core.toast.slide_start_offset = core.toast.offset_y;
        core.toast.slide_target_offset = TOAST_VISIBLE_Y;
        core.toast.slide_start_time = Instant::now();
        ensure_toast_anim_running(&mut core.toast);
    }
}

pub fn dismiss_toast(core: &mut AppCore) {
    if core.toast.hwnd.0.is_null() {
        return;
    }
    stop_toast_anim(&mut core.toast);
    unsafe {
        let _ = KillTimer(core.toast.hwnd, ID_TOAST_HOLD);
        let _ = KillTimer(core.toast.hwnd, ID_TOAST_EXPAND);
        let _ = ShowWindow(core.toast.hwnd, SW_HIDE);
    }
    core.toast.visible = false;
    core.toast.hovered = false;
    core.toast.tracking_leave = false;
    core.toast.expand_armed = false;
    core.toast.slide_mode = SlideMode::Idle;
    core.toast.offset_y = -TOAST_WIN_H;
    core.toast.release_surface();
}

fn on_toast_anim_tick(core: &mut AppCore) {
    if core.toast.slide_mode == SlideMode::Idle {
        stop_toast_anim(&mut core.toast);
        return;
    }

    let elapsed = (Instant::now() - core.toast.slide_start_time).as_secs_f32();
    let t = (elapsed / TOAST_SLIDE_SECS).clamp(0.0, 1.0);
    let eased = 1.0 - (1.0 - t).powi(3);
    core.toast.offset_y = core.toast.slide_start_offset
        + (core.toast.slide_target_offset - core.toast.slide_start_offset) * eased;

    let (x, y) = core.toast.window_pixel_pos();
    core.toast.move_layered(core.toast.hwnd, x, y);

    if t >= 1.0 {
        let mode = core.toast.slide_mode;
        core.toast.slide_mode = SlideMode::Idle;
        stop_toast_anim(&mut core.toast);
        if mode == SlideMode::SlidingIn {
            if !core.toast.hovered {
                unsafe {
                    SetTimer(core.toast.hwnd, ID_TOAST_HOLD, TOAST_HOLD_MS, None);
                }
            }
        } else if mode == SlideMode::SlidingOut {
            dismiss_toast(core);
        }
    }
}

fn start_toast_retract(core: &mut AppCore) {
    if !core.toast.visible {
        return;
    }
    core.toast.slide_mode = SlideMode::SlidingOut;
    core.toast.slide_start_offset = core.toast.offset_y;
    core.toast.slide_target_offset = -TOAST_WIN_H;
    core.toast.slide_start_time = Instant::now();
    ensure_toast_anim_running(&mut core.toast);
}

pub unsafe extern "system" fn toast_wnd_proc(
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

        WM_SETCURSOR => {
            if let Ok(hcur) = LoadCursorW(None, IDC_HAND) {
                SetCursor(hcur);
            }
            LRESULT(1)
        }

        WM_MOUSEMOVE => {
            if let Ok(mut core) = core_cell.try_borrow_mut() {
                if !core.toast.tracking_leave {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                    core.toast.tracking_leave = true;
                }
                if !core.toast.hovered {
                    core.toast.hovered = true;
                    let _ = KillTimer(hwnd, ID_TOAST_HOLD);
                }
                if !core.toast.expand_armed {
                    core.toast.expand_armed = true;
                    SetTimer(hwnd, ID_TOAST_EXPAND, TOAST_EXPAND_HOVER_MS, None);
                }
            }
            LRESULT(0)
        }

        WM_MOUSELEAVE => {
            if let Ok(mut core) = core_cell.try_borrow_mut() {
                core.toast.tracking_leave = false;
                core.toast.hovered = false;
                core.toast.expand_armed = false;
                let _ = KillTimer(hwnd, ID_TOAST_EXPAND);
                if core.toast.visible && core.toast.slide_mode == SlideMode::Idle {
                    SetTimer(hwnd, ID_TOAST_HOLD, TOAST_HOLD_MS, None);
                }
            }
            LRESULT(0)
        }

        WM_LBUTTONDOWN => {
            if let Ok(mut core) = core_cell.try_borrow_mut() {
                dismiss_toast(&mut core);
                reveal_panel(&mut core, false, 0.0);
            }
            LRESULT(0)
        }

        WM_TIMER => {
            if let Ok(mut core) = core_cell.try_borrow_mut() {
                match wparam.0 {
                    ID_TOAST_ANIM => on_toast_anim_tick(&mut core),
                    ID_TOAST_HOLD => {
                        let _ = KillTimer(hwnd, ID_TOAST_HOLD);
                        if !core.toast.hovered {
                            start_toast_retract(&mut core);
                        }
                    }
                    ID_TOAST_EXPAND => {
                        let _ = KillTimer(hwnd, ID_TOAST_EXPAND);
                        if core.toast.hovered {
                            dismiss_toast(&mut core);
                            reveal_panel(&mut core, false, 0.0);
                        }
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
    use crate::renderer::Renderer;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, GetWindowRect};

    #[test]
    fn toast_window_move_updates_rect() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let hinst = GetModuleHandleW(None).unwrap();
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
                w!("STATIC"),
                w!("ClipLineToastMoveTest"),
                WS_POPUP,
                0,
                -44,
                220,
                44,
                None,
                None,
                hinst,
                None,
            )
            .unwrap();

            let renderer = Renderer::new().unwrap();
            let mut toast = ToastState::new(&renderer.dwrite_factory).unwrap();
            toast
                .render_preview(
                    &renderer.d2d_factory,
                    &renderer.dwrite_factory,
                    &renderer.round_cap_style,
                    "测试收录文本",
                    true,
                )
                .unwrap();
            toast.present_layered(hwnd, 500, -44);

            let mut r1 = RECT::default();
            GetWindowRect(hwnd, &mut r1).unwrap();
            assert_eq!(r1.top, -44);

            toast.move_layered(hwnd, 500, 6);
            let mut r2 = RECT::default();
            GetWindowRect(hwnd, &mut r2).unwrap();
            assert_eq!(r2.top, 6);

            let _ = DestroyWindow(hwnd);
            CoUninitialize();
        }
    }

    #[test]
    #[ignore]
    fn visual_smoke_toast() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let renderer = Renderer::new().unwrap();
        let mut toast = ToastState::new(&renderer.dwrite_factory).unwrap();
        toast.dpi = 192.0; // 2x DPI crisp check

        let samples = [
            "短文本",
            "https://github.com/xscanzm/ClipLine/releases/tag/v2.0.0",
            "会议纪要：今天下午三点同步 ClipLine 新功能验收 🎉",
        ];

        let mut rows: Vec<(u32, u32, Vec<u8>)> = Vec::new();
        for (idx, txt) in samples.iter().enumerate() {
            toast.hovered = idx == 2;
            toast
                .render_preview(
                    &renderer.d2d_factory,
                    &renderer.dwrite_factory,
                    &renderer.round_cap_style,
                    txt,
                    true,
                )
                .unwrap();
            let surf = toast.surface.as_ref().unwrap();
            let len = (surf.width_px * surf.height_px * 4) as usize;
            let buf = unsafe { std::slice::from_raw_parts(surf.bits, len).to_vec() };
            rows.push((surf.width_px as u32, surf.height_px as u32, buf));
        }

        // Composite on half-light / half-dark sheet for thorough inspection
        let canvas_w = 760u32;
        let row_h = 104u32;
        let canvas_h = row_h * rows.len() as u32;
        let mut out_buf = vec![0u8; (canvas_w * canvas_h * 4) as usize];

        for (ri, (sw, sh, sbuf)) in rows.iter().enumerate() {
            let y_off = ri as u32 * row_h + (row_h - sh) / 2;
            let x_off = (canvas_w - sw) / 2;
            let is_dark = ri == 1;
            let (bg_b, bg_g, bg_r) = if is_dark {
                (48.0 / 255.0, 38.0 / 255.0, 30.0 / 255.0)
            } else {
                (226.0 / 255.0, 218.0 / 255.0, 208.0 / 255.0)
            };

            for y in 0..row_h {
                let cy = ri as u32 * row_h + y;
                for x in 0..canvas_w {
                    let d_idx = ((cy * canvas_w + x) * 4) as usize;
                    out_buf[d_idx] = (bg_b * 255.0) as u8;
                    out_buf[d_idx + 1] = (bg_g * 255.0) as u8;
                    out_buf[d_idx + 2] = (bg_r * 255.0) as u8;
                    out_buf[d_idx + 3] = 255;
                }
            }

            for y in 0..*sh {
                for x in 0..*sw {
                    let s_idx = ((y * sw + x) * 4) as usize;
                    let d_idx = (((y_off + y) * canvas_w + (x_off + x)) * 4) as usize;
                    let b = sbuf[s_idx] as f32 / 255.0;
                    let g = sbuf[s_idx + 1] as f32 / 255.0;
                    let r = sbuf[s_idx + 2] as f32 / 255.0;
                    let a = sbuf[s_idx + 3] as f32 / 255.0;
                    out_buf[d_idx] = ((b + bg_b * (1.0 - a)) * 255.0).clamp(0.0, 255.0) as u8;
                    out_buf[d_idx + 1] = ((g + bg_g * (1.0 - a)) * 255.0).clamp(0.0, 255.0) as u8;
                    out_buf[d_idx + 2] = ((r + bg_r * (1.0 - a)) * 255.0).clamp(0.0, 255.0) as u8;
                    out_buf[d_idx + 3] = 255;
                }
            }
        }

        let png = encode_bgra_buffer_to_png(canvas_w, canvas_h, &out_buf).unwrap();
        let out = std::env::temp_dir().join("clipline_toast_preview.png");
        std::fs::write(&out, &png).unwrap();
        println!("Toast preview written to: {}", out.display());
        unsafe {
            CoUninitialize();
        }
    }
}
