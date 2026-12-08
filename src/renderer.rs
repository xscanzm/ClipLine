use std::collections::HashMap;
use windows::core::w;
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{COLORREF, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
    D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1BitmapBrush, ID2D1DCRenderTarget, ID2D1Factory, ID2D1Layer, ID2D1LinearGradientBrush, ID2D1SolidColorBrush, ID2D1StrokeStyle,
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_BITMAP_BRUSH_PROPERTIES, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES,
    D2D1_BRUSH_PROPERTIES, D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_GAMMA_2_2,
    D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_LINE_JOIN_ROUND, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
    D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC,
    HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SetWindowPos, UpdateLayeredWindow, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOSIZE, ULW_ALPHA,
};
use windows::Win32::Foundation::HWND;

use crate::icons;
use crate::layout::{
    compute_card_layouts, get_list_rect, get_memo_body_rect, get_memo_header_buttons,
    get_new_memo_btn_rect, get_note_capsule_rects, get_note_header_buttons,
    get_shot_capsule_rects, get_shot_check_rect, rope_y_at, sag_amount, CardLayout, HitPart,
    Mat2D, Rect, ROPE_TOP,
};
use crate::memo::{memo_palette, parse_memo_lines, MemoLineKind};
use crate::model::{
    CardItem, FRAME_INSET, FRAME_RADIUS, MEMO_ROW_HEIGHT, PIN_HEIGHT, PIN_OVERLAP, PIN_WIDTH,
    ROW_HEIGHT, Rgba,
};
use crate::state::LineState;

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
fn col_rgba(c: Rgba) -> D2D1_COLOR_F {
    col(c.r, c.g, c.b, c.a)
}

#[inline]
fn d2d_rect(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

#[inline]
fn d2d_rrect(r: Rect, rx: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: d2d_rect(r),
        radiusX: rx,
        radiusY: rx,
    }
}

#[inline]
fn pt2(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { x, y }
}

#[inline]
fn to_d2d_matrix(m: Mat2D) -> Matrix3x2 {
    Matrix3x2 {
        M11: m.m11,
        M12: m.m12,
        M21: m.m21,
        M22: m.m22,
        M31: m.dx,
        M32: m.dy,
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub struct LayeredSurface {
    pub width_px: i32,
    pub height_px: i32,
    pub dpi: f32,
    pub mem_dc: HDC,
    pub dib: HBITMAP,
    pub old_bmp: HGDIOBJ,
    #[allow(dead_code)]
    pub bits: *mut u8,
    pub rt: ID2D1DCRenderTarget,
    pub layer_card: ID2D1Layer,
    pub solid: ID2D1SolidColorBrush,
    pub thumb_cache: HashMap<String, (u64, ID2D1BitmapBrush, f32, f32)>,
    pub dirty: bool,
}

impl Drop for LayeredSurface {
    fn drop(&mut self) {
        self.thumb_cache.clear();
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

pub struct TextFormats {
    pub hint: IDWriteTextFormat,
    pub badge_lead: IDWriteTextFormat,
    pub capsule_lead: IDWriteTextFormat,
    pub btn: IDWriteTextFormat,
    pub btn_lead: IDWriteTextFormat,
    pub card_header: IDWriteTextFormat,
    pub memo_title: IDWriteTextFormat,
    pub memo_body: IDWriteTextFormat,
    pub row: IDWriteTextFormat,
    pub row_bold: IDWriteTextFormat,
    pub row_cop: IDWriteTextFormat,
    pub time: IDWriteTextFormat,
}

pub struct Renderer {
    pub d2d_factory: ID2D1Factory,
    pub dwrite_factory: IDWriteFactory,
    pub round_cap_style: ID2D1StrokeStyle,
    pub formats: TextFormats,
    pub surface: Option<LayeredSurface>,
}

impl Renderer {
    pub fn new() -> windows::core::Result<Self> {
        unsafe {
            let d2d_factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite_factory: IDWriteFactory = DWriteCreateFactory(
                windows::Win32::Graphics::DirectWrite::DWRITE_FACTORY_TYPE_SHARED,
            )?;

            let round_cap_style = d2d_factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    ..Default::default()
                },
                None,
            )?;

            let make_fmt = |pt_size: f32,
                            weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
                            align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
                            ellipsis: bool|
             -> windows::core::Result<IDWriteTextFormat> {
                let px_dip = pt_size * 96.0 / 72.0;
                let fmt = dwrite_factory.CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    px_dip,
                    w!("zh-CN"),
                )?;
                fmt.SetTextAlignment(align)?;
                fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                if ellipsis {
                    let sign = dwrite_factory.CreateEllipsisTrimmingSign(&fmt)?;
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

            let formats = TextFormats {
                hint: make_fmt(10.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_CENTER, false)?,
                badge_lead: make_fmt(9.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, false)?,
                capsule_lead: make_fmt(8.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, false)?,
                btn: make_fmt(7.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_CENTER, false)?,
                btn_lead: make_fmt(7.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_LEADING, false)?,
                card_header: make_fmt(7.2, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, false)?,
                memo_title: make_fmt(8.6, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, true)?,
                memo_body: make_fmt(8.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, true)?,
                row: make_fmt(8.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, true)?,
                row_bold: make_fmt(8.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, false)?,
                row_cop: make_fmt(7.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, false)?,
                time: make_fmt(7.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_TRAILING, false)?,
            };

            Ok(Self {
                d2d_factory,
                dwrite_factory,
                round_cap_style,
                formats,
                surface: None,
            })
        }
    }

    pub fn release_surface(&mut self) {
        self.surface = None;
    }

    pub fn has_surface(&self) -> bool {
        self.surface.is_some()
    }

    pub fn ensure_surface(&mut self, width_px: i32, height_px: i32, dpi: f32) -> windows::core::Result<()> {
        let w = width_px.max(1);
        let h = height_px.max(1);
        if let Some(s) = &mut self.surface {
            if s.width_px == w && s.height_px == h {
                if (s.dpi - dpi).abs() > 0.1 {
                    unsafe {
                        s.rt.SetDpi(dpi, dpi);
                    }
                    s.dpi = dpi;
                    s.dirty = true;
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
            let rt = self.d2d_factory.CreateDCRenderTarget(&rt_props)?;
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

            let layer_card = rt.CreateLayer(None)?;
            let solid = rt.CreateSolidColorBrush(&col(0, 0, 0, 255), None)?;

            self.surface = Some(LayeredSurface {
                width_px: w,
                height_px: h,
                dpi,
                mem_dc,
                dib,
                old_bmp,
                bits: bits as *mut u8,
                rt,
                layer_card,
                solid,
                thumb_cache: HashMap::new(),
                dirty: true,
            });
            Ok(())
        }
    }

    pub fn render(
        &mut self,
        state: &LineState,
        scroll_x: f32,
        is_zh: bool,
        hovered_id: Option<&str>,
        hovered_part: Option<HitPart>,
        now: f64,
    ) -> windows::core::Result<()> {
        let Some(surf) = self.surface.as_mut() else {
            return Ok(());
        };
        let scale = surf.dpi / 96.0;
        let width_dip = surf.width_px as f32 / scale;
        let cards = state.visible_cards();
        let layouts = compute_card_layouts(&cards, width_dip, scroll_x);
        let selected_shot_count = state.get_selected_screenshot_count();

        // Sync thumbnail D2D bitmaps lazily (only when new or reloaded)
        let active_ids: std::collections::HashSet<&str> =
            cards.iter().map(|c| c.id.as_str()).collect();
        surf.thumb_cache.retain(|k, _| active_ids.contains(k.as_str()));

        unsafe {
            for card in &cards {
                if card.is_screenshot() {
                    if let Some(thumb) = &card.thumb {
                        let need_upload = surf
                            .thumb_cache
                            .get(&card.id)
                            .map(|(g, _, _, _)| *g != card.thumb_gen)
                            .unwrap_or(true);
                        if need_upload {
                            let props = D2D1_BITMAP_PROPERTIES {
                                pixelFormat: D2D1_PIXEL_FORMAT {
                                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                                },
                                dpiX: 96.0,
                                dpiY: 96.0,
                            };
                            if let Ok(bmp) = surf.rt.CreateBitmap(
                                windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
                                    width: thumb.width,
                                    height: thumb.height,
                                },
                                Some(thumb.bgra.as_ptr() as *const _),
                                thumb.width * 4,
                                &props,
                            ) {
                                let bprops = D2D1_BITMAP_BRUSH_PROPERTIES {
                                    extendModeX: D2D1_EXTEND_MODE_CLAMP,
                                    extendModeY: D2D1_EXTEND_MODE_CLAMP,
                                    interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                                };
                                if let Ok(brush) = surf.rt.CreateBitmapBrush(&bmp, Some(&bprops), None) {
                                    surf.thumb_cache.insert(
                                        card.id.clone(),
                                        (card.thumb_gen, brush, thumb.width as f32, thumb.height as f32),
                                    );
                                }
                            }
                        }
                    }
                }
            }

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

            // 1. Parabolic Clothesline Rope
            paint_rope(&self.d2d_factory, rt, solid, width_dip);

            // 1b. Top-left frosted "+ 便签" quick trigger pill
            paint_new_memo_pill(
                &self.dwrite_factory,
                rt,
                solid,
                &self.round_cap_style,
                &self.formats.capsule_lead,
                width_dip,
                hovered_part == Some(HitPart::NewMemoBtn),
                is_zh,
            );

            // 2. Empty hint or Cards
            if cards.is_empty() {
                paint_hint(&self.dwrite_factory, rt, solid, &self.formats.hint, width_dip, is_zh);
            } else {
                for (card, layout) in cards.iter().zip(layouts.iter()) {
                    if layout.card_rect.right < -300.0 || layout.card_rect.left > width_dip + 300.0 {
                        continue;
                    }
                    paint_card(
                        &self.d2d_factory,
                        &self.dwrite_factory,
                        rt,
                        solid,
                        &self.round_cap_style,
                        &self.formats,
                        &surf.layer_card,
                        &surf.thumb_cache,
                        card,
                        layout,
                        selected_shot_count > 0,
                        hovered_id,
                        hovered_part,
                        is_zh,
                        now,
                    );
                }

                // 4. Global Screenshot Multi-select Capsule
                if selected_shot_count > 0 {
                    paint_shot_capsule(
                        &self.d2d_factory,
                        &self.dwrite_factory,
                        rt,
                        solid,
                        &self.round_cap_style,
                        &self.formats.capsule_lead,
                        selected_shot_count,
                        width_dip,
                        hovered_part,
                        is_zh,
                    );
                }
            }

            rt.SetTransform(&Matrix3x2::identity());
            rt.EndDraw(None, None)?;
            surf.dirty = false;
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

unsafe fn make_linear_brush(
    rt: &ID2D1DCRenderTarget,
    p0: D2D_POINT_2F,
    p1: D2D_POINT_2F,
    stops: &[(f32, D2D1_COLOR_F)],
) -> Option<ID2D1LinearGradientBrush> {
    let d2d_stops: Vec<D2D1_GRADIENT_STOP> = stops
        .iter()
        .map(|&(pos, color)| D2D1_GRADIENT_STOP {
            position: pos,
            color,
        })
        .collect();
    let stop_col = rt
        .CreateGradientStopCollection(&d2d_stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
        .ok()?;
    rt.CreateLinearGradientBrush(
        &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: p0,
            endPoint: p1,
        },
        Some(&D2D1_BRUSH_PROPERTIES {
            opacity: 1.0,
            transform: Matrix3x2::identity(),
        }),
        &stop_col,
    )
    .ok()
}

unsafe fn paint_rope(
    factory: &ID2D1Factory,
    rt: &ID2D1DCRenderTarget,
    solid: &ID2D1SolidColorBrush,
    width: f32,
) {
    let sag = sag_amount(width);
    // Quadratic Bezier P0=(-20, ROPE_TOP), Q=(width/2, ROPE_TOP + 2*sag), P2=(width+20, ROPE_TOP)
    // Converted to Cubic Bezier:
    // C1 = P0 + 2/3*(Q - P0), C2 = P2 + 2/3*(Q - P2)
    let p0 = pt2(-20.0, ROPE_TOP);
    let q = pt2(width * 0.5, ROPE_TOP + 2.0 * sag);
    let p2 = pt2(width + 20.0, ROPE_TOP);
    let c1 = pt2(p0.x + (2.0 / 3.0) * (q.x - p0.x), p0.y + (2.0 / 3.0) * (q.y - p0.y));
    let c2 = pt2(p2.x + (2.0 / 3.0) * (q.x - p2.x), p2.y + (2.0 / 3.0) * (q.y - p2.y));

    let Ok(path) = factory.CreatePathGeometry() else {
        return;
    };
    if let Ok(sink) = path.Open() {
        sink.BeginFigure(p0, D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: c1,
            point2: c2,
            point3: p2,
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        let _ = sink.Close();
    }

    rt.SetTransform(&Matrix3x2::translation(0.0, 1.2));
    solid.SetColor(&col(0, 0, 0, 50));
    rt.DrawGeometry(&path, solid, 1.6, None);

    rt.SetTransform(&Matrix3x2::identity());
    solid.SetColor(&col(140, 142, 148, 220));
    rt.DrawGeometry(&path, solid, 1.2, None);

    rt.SetTransform(&Matrix3x2::translation(0.0, -0.35));
    solid.SetColor(&col(255, 255, 255, 110));
    rt.DrawGeometry(&path, solid, 0.5, None);

    rt.SetTransform(&Matrix3x2::identity());
}

#[allow(clippy::too_many_arguments)]
unsafe fn paint_new_memo_pill(
    dwrite: &IDWriteFactory,
    rt: &ID2D1DCRenderTarget,
    solid: &ID2D1SolidColorBrush,
    round_cap: &ID2D1StrokeStyle,
    fmt_lead: &IDWriteTextFormat,
    width: f32,
    hovered: bool,
    is_zh: bool,
) {
    let rect = get_new_memo_btn_rect(width);
    paint_capsule_shell(rt, solid, rect);
    if hovered {
        solid.SetColor(&col(59, 130, 246, 24));
        rt.FillRoundedRectangle(
            &d2d_rrect(rect.adjusted(1.5, 1.5, -1.5, -1.5), (rect.height() - 3.0) * 0.5),
            solid,
        );
    }
    solid.SetColor(&if hovered {
        col(37, 99, 235, 255)
    } else {
        col(30, 41, 59, 245)
    });
    let label = if is_zh { "便签" } else { "Note" };
    draw_icon_text_centered(dwrite, rt, solid, fmt_lead, rect, label, 9.5, 5.0, |ix, iy| {
        icons::draw_icon_plus(rt, solid, round_cap, ix, iy, 3.8, 1.65);
    });
}

unsafe fn paint_hint(
    dwrite: &IDWriteFactory,
    rt: &ID2D1DCRenderTarget,
    solid: &ID2D1SolidColorBrush,
    fmt: &IDWriteTextFormat,
    width: f32,
    is_zh: bool,
) {
    let text = if is_zh {
        "截图、复制文字，或点左上角「+ 便签」开始记录"
    } else {
        "Take a shot, copy text, or click + Note"
    };
    let wtext = to_wide(text);
    let Ok(layout): Result<IDWriteTextLayout, _> = dwrite.CreateTextLayout(&wtext, fmt, 800.0, 40.0) else {
        return;
    };
    let mut metrics = Default::default();
    if layout.GetMetrics(&mut metrics).is_err() {
        return;
    }

    let badge_w = metrics.widthIncludingTrailingWhitespace + 36.0;
    let badge_h = metrics.height + 14.0;
    let badge_x = (width - badge_w) * 0.5;
    let badge_y = rope_y_at(width * 0.5, width) + 36.0;
    let rect = Rect::from_xywh(badge_x, badge_y, badge_w, badge_h);
    let rr = d2d_rrect(rect, badge_h * 0.5);

    solid.SetColor(&col(255, 255, 255, 175));
    rt.FillRoundedRectangle(&rr, solid);
    solid.SetColor(&col(255, 255, 255, 210));
    rt.DrawRoundedRectangle(&rr, solid, 0.8, None);

    solid.SetColor(&col(80, 85, 95, 220));
    rt.DrawText(
        &wtext,
        fmt,
        &d2d_rect(rect),
        solid,
        D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
        Default::default(),
    );
}

#[allow(clippy::too_many_arguments)]
unsafe fn paint_card(
    d2d: &ID2D1Factory,
    _dwrite: &IDWriteFactory,
    rt: &ID2D1DCRenderTarget,
    solid: &ID2D1SolidColorBrush,
    round_cap: &ID2D1StrokeStyle,
    formats: &TextFormats,
    layer_card: &ID2D1Layer,
    thumb_cache: &HashMap<String, (u64, ID2D1BitmapBrush, f32, f32)>,
    item: &CardItem,
    layout: &CardLayout,
    has_any_selected_shot: bool,
    hovered_id: Option<&str>,
    hovered_part: Option<HitPart>,
    is_zh: bool,
    now: f64,
) {
    rt.SetTransform(&to_d2d_matrix(layout.transform));

    let pushed_fade = if item.falling {
        let p = item.fall_progress;
        let alpha = (1.0 - p * p * p).max(0.0);
        let params = D2D1_LAYER_PARAMETERS {
            contentBounds: D2D_RECT_F {
                left: layout.card_rect.left - 80.0,
                top: layout.card_rect.top - 80.0,
                right: layout.card_rect.right + 80.0,
                bottom: layout.card_rect.bottom + 80.0,
            },
            geometricMask: std::mem::ManuallyDrop::new(None),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(),
            opacity: alpha,
            opacityBrush: std::mem::ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS_NONE,
        };
        rt.PushLayer(&params, layer_card);
        true
    } else {
        false
    };

    let card_rect = layout.card_rect;

    // A. Drop Shadow
    let shadow_rect = card_rect.adjusted(0.0, 5.0, 0.0, 5.0);
    let shadow_radius = if item.is_note() || item.is_memo() { 10.0 } else { FRAME_RADIUS };
    solid.SetColor(&col(0, 0, 0, if item.hovered { 58 } else { 36 }));
    rt.FillRoundedRectangle(&d2d_rrect(shadow_rect, shadow_radius), solid);

    // B. Card Body
    if item.is_memo() {
        paint_memo_card(
            d2d,
            _dwrite,
            rt,
            solid,
            round_cap,
            formats,
            item,
            card_rect,
            hovered_id,
            hovered_part,
            is_zh,
        );
    } else if item.is_note() {
        paint_sticky_note(
            d2d,
            _dwrite,
            rt,
            solid,
            round_cap,
            formats,
            item,
            card_rect,
            hovered_id,
            hovered_part,
            is_zh,
            now,
        );
    } else {
        paint_screenshot_card(
            rt,
            solid,
            thumb_cache,
            item,
            card_rect,
        );
    }

    // C. Clothespin (Brushed Aluminum Clip)
    let pin_x = layout.anchor.x - PIN_WIDTH * 0.5;
    let pin_y = card_rect.top - PIN_HEIGHT + PIN_OVERLAP;
    let pin_rect = Rect::from_xywh(pin_x, pin_y, PIN_WIDTH, PIN_HEIGHT);

    solid.SetColor(&col(0, 0, 0, 65));
    rt.FillRoundedRectangle(&d2d_rrect(pin_rect.adjusted(0.0, 1.5, 0.0, 1.5), 3.5), solid);

    if let Some(pin_grad) = make_linear_brush(
        rt,
        pt2(pin_rect.left, pin_rect.top),
        pt2(pin_rect.right, pin_rect.top),
        &[
            (0.0, col(178, 182, 190, 255)),
            (0.35, col(242, 245, 250, 255)),
            (0.65, col(210, 215, 224, 255)),
            (1.0, col(158, 162, 172, 255)),
        ],
    ) {
        rt.FillRoundedRectangle(&d2d_rrect(pin_rect, 3.5), &pin_grad);
    }
    if let Some(pin_stroke) = make_linear_brush(
        rt,
        pt2(pin_rect.left, pin_rect.top),
        pt2(pin_rect.left, pin_rect.bottom),
        &[
            (0.0, col(255, 255, 255, 220)),
            (1.0, col(0, 0, 0, 50)),
        ],
    ) {
        rt.DrawRoundedRectangle(&d2d_rrect(pin_rect, 3.5), &pin_stroke, 0.6, None);
    }

    let slot_rect = Rect::from_xywh(layout.anchor.x - 2.5, pin_y + 8.5, 5.0, 1.4);
    solid.SetColor(&col(0, 0, 0, 85));
    rt.FillRoundedRectangle(&d2d_rrect(slot_rect, 0.7), solid);

    // D. Discard Button ("✕") on hover
    if item.hovered && !item.falling {
        let cr = layout.cross_rect;
        let ell = D2D1_ELLIPSE {
            point: pt2(cr.center_x(), cr.center_y()),
            radiusX: cr.width() * 0.5,
            radiusY: cr.height() * 0.5,
        };
        solid.SetColor(&col(255, 255, 255, 225));
        rt.FillEllipse(&ell, solid);
        solid.SetColor(&col(0, 0, 0, 25));
        rt.DrawEllipse(&ell, solid, 0.8, None);

        let cx = cr.center_x();
        let cy = cr.center_y();
        solid.SetColor(&col(40, 45, 55, 220));
        icons::draw_icon_close(rt, solid, round_cap, cx, cy, 3.6, 1.6);
    }

    // E. Checkbox on Screenshot Card
    if item.is_screenshot() && !item.falling && (item.hovered || item.selected || has_any_selected_shot) {
        let chk = get_shot_check_rect(card_rect);
        let ell = D2D1_ELLIPSE {
            point: pt2(chk.center_x(), chk.center_y()),
            radiusX: chk.width() * 0.5,
            radiusY: chk.height() * 0.5,
        };
        if item.selected {
            solid.SetColor(&col(66, 133, 244, 255));
            rt.FillEllipse(&ell, solid);
            solid.SetColor(&col(255, 255, 255, 255));
            rt.DrawEllipse(&ell, solid, 1.2, None);

            let cx = chk.center_x();
            let cy = chk.center_y();
            rt.DrawLine(pt2(cx - 3.5, cy), pt2(cx - 0.8, cy + 2.8), solid, 1.5, Some(round_cap));
            rt.DrawLine(pt2(cx - 0.8, cy + 2.8), pt2(cx + 4.0, cy - 2.8), solid, 1.5, Some(round_cap));
        } else {
            solid.SetColor(&col(255, 255, 255, 220));
            rt.FillEllipse(&ell, solid);
            solid.SetColor(&col(120, 130, 145, 180));
            rt.DrawEllipse(&ell, solid, 1.1, None);
        }
    }

    // F. Note Card Multi-select Capsule OR G. Copied Badge
    if item.is_note() && !item.selected_snippet_ids.is_empty() {
        let (tot_nc, copy_nc, close_nc) = get_note_capsule_rects(item, card_rect);
        if tot_nc.is_valid() {
            paint_note_capsule(
                d2d,
                _dwrite,
                rt,
                solid,
                round_cap,
                &formats.capsule_lead,
                item,
                tot_nc,
                copy_nc,
                close_nc,
                hovered_id,
                hovered_part,
                is_zh,
            );
        }
    } else if item.is_copied(now) || item.is_row_copied(now) {
        let badge_alpha = if item.is_copied(now) {
            item.copied_alpha(now)
        } else {
            item.copied_row_alpha(now)
        };
        if badge_alpha > 0.01 {
            let copied_text = if is_zh { "已复制" } else { "Copied" };
            let wtext = to_wide(copied_text);
            let icon_sz = 10.0;
            let gap = 4.5;
            let mut text_w = 38.0;
            if let Ok(tl) = _dwrite.CreateTextLayout(&wtext, &formats.badge_lead, 300.0, 30.0) {
                let mut m = Default::default();
                if tl.GetMetrics(&mut m).is_ok() {
                    text_w = m.widthIncludingTrailingWhitespace;
                }
            }
            let cw = icon_sz + gap + text_w + 22.0;
            let ch = 26.0;
            let cx = card_rect.center_x() - cw * 0.5;
            let cy = card_rect.bottom + 8.0;
            let badge_rect = Rect::from_xywh(cx, cy, cw, ch);

            let a_amb = (22.0 * badge_alpha) as u8;
            let a_con = (24.0 * badge_alpha) as u8;
            let a252 = (252.0 * badge_alpha) as u8;
            let a24 = (24.0 * badge_alpha) as u8;
            let a255 = (255.0 * badge_alpha) as u8;

            solid.SetColor(&col(0, 0, 0, a_amb));
            rt.FillRoundedRectangle(&d2d_rrect(badge_rect.adjusted(0.0, 2.5, 0.0, 2.5), ch * 0.5), solid);
            solid.SetColor(&col(0, 0, 0, a_con));
            rt.FillRoundedRectangle(&d2d_rrect(badge_rect.adjusted(0.0, 1.0, 0.0, 1.0), ch * 0.5), solid);

            solid.SetColor(&col(255, 255, 255, a252));
            rt.FillRoundedRectangle(&d2d_rrect(badge_rect, ch * 0.5), solid);
            solid.SetColor(&col(15, 23, 42, a24));
            rt.DrawRoundedRectangle(&d2d_rrect(badge_rect, ch * 0.5), solid, 0.85, None);

            solid.SetColor(&col(22, 130, 58, a255));
            draw_icon_text_centered(
                _dwrite,
                rt,
                solid,
                &formats.badge_lead,
                badge_rect,
                copied_text,
                icon_sz,
                gap,
                |ix, iy| {
                    icons::draw_icon_check(rt, solid, round_cap, ix, iy, icon_sz, 1.65);
                },
            );
        }
    }

    if pushed_fade {
        rt.PopLayer();
    }
    rt.SetTransform(&Matrix3x2::identity());
}

unsafe fn paint_capsule_shell(
    rt: &ID2D1DCRenderTarget,
    solid: &ID2D1SolidColorBrush,
    tot: Rect,
) {
    let rad = tot.height() * 0.5;
    // Two-pass soft frosted-glass shadow
    solid.SetColor(&col(0, 0, 0, 22));
    rt.FillRoundedRectangle(&d2d_rrect(tot.adjusted(0.0, 3.0, 0.0, 3.0), rad), solid);
    solid.SetColor(&col(0, 0, 0, 26));
    rt.FillRoundedRectangle(&d2d_rrect(tot.adjusted(0.0, 1.0, 0.0, 1.0), rad), solid);

    solid.SetColor(&col(255, 255, 255, 252));
    rt.FillRoundedRectangle(&d2d_rrect(tot, rad), solid);
    solid.SetColor(&col(15, 23, 42, 24));
    rt.DrawRoundedRectangle(&d2d_rrect(tot, rad), solid, 0.85, None);
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_icon_text_centered<F>(
    dwrite: &IDWriteFactory,
    rt: &ID2D1DCRenderTarget,
    solid: &ID2D1SolidColorBrush,
    fmt_lead: &IDWriteTextFormat,
    bounds: Rect,
    text: &str,
    icon_size: f32,
    gap: f32,
    draw_icon: F,
) where
    F: FnOnce(f32, f32),
{
    let wtext = to_wide(text);
    let Ok(tl) = dwrite.CreateTextLayout(&wtext, fmt_lead, bounds.width().max(240.0), bounds.height().max(24.0)) else {
        return;
    };
    let mut metrics = Default::default();
    if tl.GetMetrics(&mut metrics).is_err() {
        return;
    }
    let text_w = metrics.widthIncludingTrailingWhitespace;
    let total_w = icon_size + gap + text_w;
    let start_x = bounds.center_x() - total_w * 0.5;
    let cy = bounds.center_y();

    draw_icon(start_x + icon_size * 0.5, cy);
    rt.DrawTextLayout(
        pt2(start_x + icon_size + gap, bounds.top),
        &tl,
        solid,
        D2D1_DRAW_TEXT_OPTIONS_NONE,
    );
}

#[allow(clippy::too_many_arguments)]
unsafe fn paint_note_capsule(
    d2d: &ID2D1Factory,
    dwrite: &IDWriteFactory,
    rt: &ID2D1DCRenderTarget,
    solid: &ID2D1SolidColorBrush,
    round_cap: &ID2D1StrokeStyle,
    fmt_lead: &IDWriteTextFormat,
    item: &CardItem,
    tot: Rect,
    copy_rect: Rect,
    close_rect: Rect,
    hovered_id: Option<&str>,
    hovered_part: Option<HitPart>,
    is_zh: bool,
) {
    let count = item.selected_snippet_ids.len();
    paint_capsule_shell(rt, solid, tot);

    let same_card = hovered_id == Some(item.id.as_str());
    let is_copy_hov = same_card && hovered_part == Some(HitPart::NoteCapsuleCopy);
    if is_copy_hov {
        solid.SetColor(&col(59, 130, 246, 26));
        rt.FillRoundedRectangle(
            &d2d_rrect(copy_rect.adjusted(2.0, 2.0, -2.0, -2.0), (tot.height() - 4.0) * 0.5),
            solid,
        );
    }

    let label = if is_zh {
        format!("复制所选 ({count})")
    } else {
        format!("Copy ({count})")
    };
    solid.SetColor(&if is_copy_hov {
        col(37, 99, 235, 255)
    } else {
        col(30, 41, 59, 255)
    });
    let icon_sz = 11.0;
    draw_icon_text_centered(dwrite, rt, solid, fmt_lead, copy_rect, &label, icon_sz, 5.0, |ix, iy| {
        icons::draw_icon_copy(d2d, rt, solid, round_cap, ix, iy, icon_sz);
    });

    let sep_x = copy_rect.right + 2.0;
    solid.SetColor(&col(15, 23, 42, 24));
    rt.DrawLine(pt2(sep_x, tot.top + 5.5), pt2(sep_x, tot.bottom - 5.5), solid, 0.85, None);

    let is_close_hov = same_card && hovered_part == Some(HitPart::NoteCapsuleClose);
    if is_close_hov {
        let cr = close_rect.adjusted(2.0, 2.0, -2.0, -2.0);
        solid.SetColor(&col(220, 60, 60, 35));
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: pt2(cr.center_x(), cr.center_y()),
                radiusX: cr.width() * 0.5,
                radiusY: cr.height() * 0.5,
            },
            solid,
        );
    }

    solid.SetColor(&if is_close_hov {
        col(210, 50, 50, 255)
    } else {
        col(130, 135, 145, 255)
    });
    icons::draw_icon_close(rt, solid, round_cap, close_rect.center_x(), close_rect.center_y(), 3.2, 1.4);
}

#[allow(clippy::too_many_arguments)]
unsafe fn paint_shot_capsule(
    d2d: &ID2D1Factory,
    dwrite: &IDWriteFactory,
    rt: &ID2D1DCRenderTarget,
    solid: &ID2D1SolidColorBrush,
    round_cap: &ID2D1StrokeStyle,
    fmt_lead: &IDWriteTextFormat,
    selected_count: usize,
    width: f32,
    hovered_part: Option<HitPart>,
    is_zh: bool,
) {
    let (tot, copy_rect, stitch_rect, close_rect) = get_shot_capsule_rects(selected_count, width);
    if !tot.is_valid() {
        return;
    }
    paint_capsule_shell(rt, solid, tot);

    let is_copy_hov = hovered_part == Some(HitPart::ShotCapsuleCopy);
    if is_copy_hov {
        solid.SetColor(&col(59, 130, 246, 26));
        rt.FillRoundedRectangle(
            &d2d_rrect(copy_rect.adjusted(2.0, 2.0, -2.0, -2.0), (tot.height() - 4.0) * 0.5),
            solid,
        );
    }
    let cp_txt = if is_zh {
        format!("批量复制 ({selected_count})")
    } else {
        format!("Copy ({selected_count})")
    };
    solid.SetColor(&if is_copy_hov {
        col(37, 99, 235, 255)
    } else {
        col(30, 41, 59, 255)
    });
    let cp_icon_sz = 11.5;
    draw_icon_text_centered(dwrite, rt, solid, fmt_lead, copy_rect, &cp_txt, cp_icon_sz, 5.0, |ix, iy| {
        icons::draw_icon_copy(d2d, rt, solid, round_cap, ix, iy, cp_icon_sz);
    });

    let sep1_x = copy_rect.right + 3.0;
    solid.SetColor(&col(15, 23, 42, 24));
    rt.DrawLine(pt2(sep1_x, tot.top + 6.5), pt2(sep1_x, tot.bottom - 6.5), solid, 0.9, None);

    let is_stitch_hov = hovered_part == Some(HitPart::ShotCapsuleStitch);
    if is_stitch_hov {
        solid.SetColor(&col(59, 130, 246, 26));
        rt.FillRoundedRectangle(
            &d2d_rrect(stitch_rect.adjusted(2.0, 2.0, -2.0, -2.0), (tot.height() - 4.0) * 0.5),
            solid,
        );
    }
    let st_txt = if is_zh { "拼长图" } else { "Stitch" };
    solid.SetColor(&if is_stitch_hov {
        col(37, 99, 235, 255)
    } else {
        col(51, 65, 85, 255)
    });
    let st_icon_sz = 11.5;
    draw_icon_text_centered(dwrite, rt, solid, fmt_lead, stitch_rect, st_txt, st_icon_sz, 5.0, |ix, iy| {
        icons::draw_icon_stitch(rt, solid, round_cap, ix, iy, st_icon_sz);
    });

    let sep2_x = stitch_rect.right + 3.0;
    solid.SetColor(&col(15, 23, 42, 24));
    rt.DrawLine(pt2(sep2_x, tot.top + 6.5), pt2(sep2_x, tot.bottom - 6.5), solid, 0.9, None);

    let is_close_hov = hovered_part == Some(HitPart::ShotCapsuleClose);
    if is_close_hov {
        let cr = close_rect.adjusted(3.0, 3.0, -3.0, -3.0);
        solid.SetColor(&col(220, 60, 60, 35));
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: pt2(cr.center_x(), cr.center_y()),
                radiusX: cr.width() * 0.5,
                radiusY: cr.height() * 0.5,
            },
            solid,
        );
    }

    solid.SetColor(&if is_close_hov {
        col(210, 50, 50, 255)
    } else {
        col(130, 135, 145, 255)
    });
    icons::draw_icon_close(rt, solid, round_cap, close_rect.center_x(), close_rect.center_y(), 3.6, 1.5);
}

#[allow(clippy::too_many_arguments)]
unsafe fn paint_sticky_note(
    d2d: &ID2D1Factory,
    dwrite: &IDWriteFactory,
    rt: &ID2D1DCRenderTarget,
    solid: &ID2D1SolidColorBrush,
    round_cap: &ID2D1StrokeStyle,
    formats: &TextFormats,
    item: &CardItem,
    card_rect: Rect,
    hovered_id: Option<&str>,
    hovered_part: Option<HitPart>,
    is_zh: bool,
    now: f64,
) {
    let p = item.palette();
    let rr = d2d_rrect(card_rect, 12.0);

    // 1. Pastel Note Body
    if let Some(bg) = make_linear_brush(
        rt,
        pt2(card_rect.left, card_rect.top),
        pt2(card_rect.left, card_rect.bottom),
        &[(0.0, col_rgba(p.bg_top)), (1.0, col_rgba(p.bg_bot))],
    ) {
        rt.FillRoundedRectangle(&rr, &bg);
    }
    solid.SetColor(&col_rgba(p.border));
    rt.DrawRoundedRectangle(&rr, solid, 0.9, None);

    // 2. Dog-ear Fold at Bottom-Right
    let fold_size = 12.0;
    let br_x = card_rect.right;
    let br_y = card_rect.bottom;
    if let Ok(fold_path) = d2d.CreatePathGeometry() {
        if let Ok(sink) = fold_path.Open() {
            sink.BeginFigure(pt2(br_x - fold_size, br_y), windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(pt2(br_x, br_y - fold_size));
            sink.AddLine(pt2(br_x - fold_size, br_y - fold_size));
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            let _ = sink.Close();
        }
        solid.SetColor(&col_rgba(p.fold));
        rt.FillGeometry(&fold_path, solid, None);
        solid.SetColor(&col_rgba(p.border));
        rt.DrawGeometry(&fold_path, solid, 0.8, None);
    }

    // 3. Header Title + Buttons
    let title_lbl = if is_zh { "剪贴文本" } else { "Clipboard" };
    let title_rect = Rect::from_xywh(card_rect.left + 8.0, card_rect.top + 3.0, 86.0, 18.0);
    solid.SetColor(&col_rgba(p.subtext));
    rt.DrawText(
        &to_wide(title_lbl),
        &formats.card_header,
        &d2d_rect(title_rect),
        solid,
        D2D1_DRAW_TEXT_OPTIONS_CLIP,
        Default::default(),
    );

    let (btn1, btn2) = get_note_header_buttons(item, card_rect);
    let same_card = hovered_id == Some(item.id.as_str());
    if btn1.is_valid() {
        let is_b1_hov = same_card && matches!(hovered_part, Some(HitPart::NoteBtnSelect | HitPart::NoteBtnAll));
        let b1_rr = d2d_rrect(btn1, 3.5);
        solid.SetColor(&col(0, 0, 0, if is_b1_hov { 22 } else { 10 }));
        rt.FillRoundedRectangle(&b1_rr, solid);
        solid.SetColor(&col_rgba(p.border));
        rt.DrawRoundedRectangle(&b1_rr, solid, 0.7, None);

        solid.SetColor(&col_rgba(p.text));
        if !item.multi_select_mode {
            let lbl = if is_zh { "多选" } else { "Select" };
            let icon_sz = 8.5;
            draw_icon_text_centered(dwrite, rt, solid, &formats.btn_lead, btn1, lbl, icon_sz, 3.5, |ix, iy| {
                icons::draw_icon_check_square(rt, solid, round_cap, ix, iy, icon_sz);
            });
        } else {
            let lbl = if is_zh { "全选" } else { "All" };
            rt.DrawText(
                &to_wide(lbl),
                &formats.btn,
                &d2d_rect(btn1),
                solid,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                Default::default(),
            );
        }
    }

    if btn2.is_valid() {
        let is_b2_hov = same_card && hovered_part == Some(HitPart::NoteBtnExit);
        let b2_rr = d2d_rrect(btn2, 3.5);
        solid.SetColor(&col(220, 50, 50, if is_b2_hov { 30 } else { 12 }));
        rt.FillRoundedRectangle(&b2_rr, solid);
        solid.SetColor(&col(220, 50, 50, if is_b2_hov { 160 } else { 80 }));
        rt.DrawRoundedRectangle(&b2_rr, solid, 0.7, None);

        solid.SetColor(&if is_b2_hov { col(200, 40, 40, 255) } else { col_rgba(p.text) });
        let exit_lbl = if is_zh { "退出" } else { "Exit" };
        rt.DrawText(
            &to_wide(exit_lbl),
            &formats.btn,
            &d2d_rect(btn2),
            solid,
            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            Default::default(),
        );
    }

    // Divider line
    solid.SetColor(&col_rgba(p.border));
    rt.DrawLine(
        pt2(card_rect.left + 6.0, card_rect.top + 23.0),
        pt2(card_rect.right - 6.0, card_rect.top + 23.0),
        solid,
        0.6,
        None,
    );

    // 4. Snippets List Viewport
    let list_rect = get_list_rect(card_rect);
    rt.PushAxisAlignedClip(&d2d_rect(list_rect), D2D1_ANTIALIAS_MODE_ALIASED);

    let row_copied_active = item.is_row_copied(now);
    for (idx, snip) in item.snippets.iter().enumerate() {
        let row_y = list_rect.top + (idx as f32) * ROW_HEIGHT - item.scroll_y;
        if row_y + ROW_HEIGHT < list_rect.top - 2.0 || row_y > list_rect.bottom + 2.0 {
            continue;
        }
        let row_rect = Rect::from_xywh(list_rect.left, row_y, list_rect.width(), ROW_HEIGHT);
        let is_selected = item.selected_snippet_ids.contains(&snip.id);
        let is_hover = item.hovered && item.hovered_row_idx == Some(idx);
        let is_copied = row_copied_active && item.copied_row_idx == Some(idx);

        if is_copied {
            let r = d2d_rrect(row_rect.adjusted(1.0, 1.0, -1.0, -1.0), 3.0);
            solid.SetColor(&col(76, 175, 80, 50));
            rt.FillRoundedRectangle(&r, solid);
            solid.SetColor(&col(76, 175, 80, 180));
            rt.DrawRoundedRectangle(&r, solid, 0.8, None);
        } else if is_selected {
            let r = d2d_rrect(row_rect.adjusted(1.0, 1.0, -1.0, -1.0), 3.0);
            solid.SetColor(&col(66, 133, 244, 45));
            rt.FillRoundedRectangle(&r, solid);
            solid.SetColor(&col(66, 133, 244, 180));
            rt.DrawRoundedRectangle(&r, solid, 0.9, None);
        } else if is_hover {
            let r = d2d_rrect(row_rect.adjusted(1.0, 1.0, -1.0, -1.0), 3.0);
            solid.SetColor(&col_rgba(p.highlight));
            rt.FillRoundedRectangle(&r, solid);
        }

        // Index or Selection Checkbox
        if is_selected {
            let chk_box = Rect::from_xywh(row_rect.left + 3.0, row_y + 4.5, 13.0, 13.0);
            solid.SetColor(&col(66, 133, 244, 255));
            rt.FillRoundedRectangle(&d2d_rrect(chk_box, 2.5), solid);
            solid.SetColor(&col(255, 255, 255, 255));
            let cx = chk_box.center_x();
            let cy = chk_box.center_y();
            rt.DrawLine(pt2(cx - 3.2, cy), pt2(cx - 0.8, cy + 2.5), solid, 1.3, Some(round_cap));
            rt.DrawLine(pt2(cx - 0.8, cy + 2.5), pt2(cx + 3.4, cy - 2.5), solid, 1.3, Some(round_cap));
        } else if item.multi_select_mode {
            let chk_box = Rect::from_xywh(row_rect.left + 3.0, row_y + 4.5, 13.0, 13.0);
            solid.SetColor(&col_rgba(p.subtext));
            rt.DrawRoundedRectangle(&d2d_rrect(chk_box, 2.5), solid, 1.0, None);
        } else {
            let num_rect = Rect::from_xywh(row_rect.left + 2.0, row_y, 18.0, ROW_HEIGHT);
            let num_str = format!("{}.", idx + 1 + item.card_index * 10);
            solid.SetColor(&if is_copied { col(46, 125, 50, 255) } else { col_rgba(p.subtext) });
            rt.DrawText(
                &to_wide(&num_str),
                if is_copied { &formats.row_bold } else { &formats.row },
                &d2d_rect(num_rect),
                solid,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                Default::default(),
            );
        }

        // Single-line normalized preview text with ellipsis
        let text_x = row_rect.left + 20.0;
        let right_reserved = if is_copied { 50.0 } else { 35.0 };
        let text_w = (row_rect.width() - 20.0 - right_reserved).max(24.0);
        let text_rect = Rect::from_xywh(text_x, row_y, text_w, ROW_HEIGHT);
        let clean_text: String = snip.text.split_whitespace().collect::<Vec<_>>().join(" ");

        solid.SetColor(&if is_copied {
            col(30, 100, 40, 255)
        } else if snip.is_url {
            col(30, 90, 180, 255)
        } else {
            col_rgba(p.text)
        });
        rt.DrawText(
            &to_wide(&clean_text),
            &formats.row,
            &d2d_rect(text_rect),
            solid,
            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_CLIP,
            Default::default(),
        );

        // Right side: Copied pill / hover delete + time / time
        if is_copied {
            let cop_w = 44.0;
            let cop_rect = Rect::from_xywh(row_rect.right - cop_w - 2.0, row_y + 3.0, cop_w, ROW_HEIGHT - 6.0);
            let cr = d2d_rrect(cop_rect, 3.0);
            solid.SetColor(&col(46, 125, 50, 45));
            rt.FillRoundedRectangle(&cr, solid);
            solid.SetColor(&col(46, 125, 50, 180));
            rt.DrawRoundedRectangle(&cr, solid, 0.8, None);
            solid.SetColor(&col(25, 120, 45, 255));
            rt.DrawText(
                &to_wide(if is_zh { "已复制" } else { "Copied" }),
                &formats.row_cop,
                &d2d_rect(cop_rect),
                solid,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                Default::default(),
            );
        } else if is_hover {
            let del_rect = Rect::from_xywh(row_rect.right - 17.0, row_y + 3.0, 15.0, 15.0);
            let is_del_hov = item.hovered_del_row == Some(idx);
            let ell = D2D1_ELLIPSE {
                point: pt2(del_rect.center_x(), del_rect.center_y()),
                radiusX: del_rect.width() * 0.5,
                radiusY: del_rect.height() * 0.5,
            };
            if is_del_hov {
                solid.SetColor(&col(235, 75, 75, 210));
                rt.FillEllipse(&ell, solid);
                solid.SetColor(&col(200, 40, 40, 240));
                rt.DrawEllipse(&ell, solid, 0.8, None);
                solid.SetColor(&col(255, 255, 255, 255));
            } else {
                solid.SetColor(&col(0, 0, 0, 20));
                rt.FillEllipse(&ell, solid);
                solid.SetColor(&col(0, 0, 0, 30));
                rt.DrawEllipse(&ell, solid, 0.6, None);
                solid.SetColor(&col_rgba(p.subtext));
            }

            let dcx = del_rect.center_x();
            let dcy = del_rect.center_y();
            let dr = 2.6;
            rt.DrawLine(pt2(dcx - dr, dcy - dr), pt2(dcx + dr, dcy + dr), solid, if is_del_hov { 1.4 } else { 1.2 }, Some(round_cap));
            rt.DrawLine(pt2(dcx - dr, dcy + dr), pt2(dcx + dr, dcy - dr), solid, if is_del_hov { 1.4 } else { 1.2 }, Some(round_cap));

            let time_rect = Rect::from_xywh(row_rect.right - 45.0, row_y, 26.0, ROW_HEIGHT);
            solid.SetColor(&col_rgba(p.subtext));
            rt.DrawText(
                &to_wide(&snip.time_ago_str(now)),
                &formats.time,
                &d2d_rect(time_rect),
                solid,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                Default::default(),
            );
        } else {
            let time_rect = Rect::from_xywh(row_rect.right - 34.0, row_y, 30.0, ROW_HEIGHT);
            solid.SetColor(&col_rgba(p.subtext));
            rt.DrawText(
                &to_wide(&snip.time_ago_str(now)),
                &formats.time,
                &d2d_rect(time_rect),
                solid,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                Default::default(),
            );
        }
    }

    rt.PopAxisAlignedClip();

    // 5. Scrollbar indicator (if > 10 snippets ever occurred)
    let max_scroll = item.max_scroll_y();
    if max_scroll > 0.0 {
        let visible_h = list_rect.height();
        let total_content_h = (item.snippets.len() as f32) * ROW_HEIGHT;
        let bar_track_h = visible_h - 8.0;
        let thumb_h = (bar_track_h * (visible_h / total_content_h)).max(16.0);
        let ratio = (item.scroll_y / max_scroll).clamp(0.0, 1.0);
        let thumb_y = list_rect.top + 4.0 + ratio * (bar_track_h - thumb_h);
        let thumb_rect = Rect::from_xywh(card_rect.right - 5.0, thumb_y, 2.5, thumb_h);
        solid.SetColor(&col(0, 0, 0, if item.hovered { 45 } else { 25 }));
        rt.FillRoundedRectangle(&d2d_rrect(thumb_rect, 1.25), solid);
    }
}

unsafe fn paint_screenshot_card(
    rt: &ID2D1DCRenderTarget,
    solid: &ID2D1SolidColorBrush,
    thumb_cache: &HashMap<String, (u64, ID2D1BitmapBrush, f32, f32)>,
    item: &CardItem,
    card_rect: Rect,
) {
    let rr = d2d_rrect(card_rect, FRAME_RADIUS);
    if let Some(glass) = make_linear_brush(
        rt,
        pt2(card_rect.left, card_rect.top),
        pt2(card_rect.left, card_rect.bottom),
        &[(0.0, col(255, 255, 255, 235)), (1.0, col(245, 248, 252, 210))],
    ) {
        rt.FillRoundedRectangle(&rr, &glass);
    }

    if item.selected {
        solid.SetColor(&col(66, 133, 244, 255));
        rt.DrawRoundedRectangle(&rr, solid, 2.2, None);
    } else {
        if let Some(border) = make_linear_brush(
            rt,
            pt2(card_rect.left, card_rect.top),
            pt2(card_rect.left, card_rect.bottom),
            &[
                (0.0, col(255, 255, 255, 240)),
                (0.5, col(255, 255, 255, 120)),
                (1.0, col(210, 220, 235, 140)),
            ],
        ) {
            rt.DrawRoundedRectangle(&rr, &border, 1.0, None);
        }
        solid.SetColor(&col(0, 0, 0, 18));
        rt.DrawRoundedRectangle(&rr, solid, 0.5, None);
    }

    let photo_rect = card_rect.adjusted(FRAME_INSET, FRAME_INSET, -FRAME_INSET, -FRAME_INSET);
    let inner_radius = (FRAME_RADIUS - FRAME_INSET).max(2.0);
    let inner_rr = d2d_rrect(photo_rect, inner_radius);

    if let Some((_, brush, bw, bh)) = thumb_cache.get(&item.id) {
        let px = photo_rect.left + (photo_rect.width() - item.photo_w) * 0.5;
        let py = photo_rect.top + (photo_rect.height() - item.photo_h) * 0.5;
        let sx = if *bw > 0.0 { item.photo_w / *bw } else { 1.0 };
        let sy = if *bh > 0.0 { item.photo_h / *bh } else { 1.0 };
        brush.SetTransform(&Matrix3x2 {
            M11: sx,
            M12: 0.0,
            M21: 0.0,
            M22: sy,
            M31: px,
            M32: py,
        });
        rt.FillRoundedRectangle(&inner_rr, brush);
    } else {
        solid.SetColor(&col(230, 235, 242, 255));
        rt.FillRoundedRectangle(&inner_rr, solid);
    }

    solid.SetColor(&col(255, 255, 255, 55));
    rt.DrawRoundedRectangle(&inner_rr, solid, 0.6, None);
}

#[allow(clippy::too_many_arguments)]
unsafe fn paint_memo_card(
    d2d: &ID2D1Factory,
    dwrite: &IDWriteFactory,
    rt: &ID2D1DCRenderTarget,
    solid: &ID2D1SolidColorBrush,
    round_cap: &ID2D1StrokeStyle,
    formats: &TextFormats,
    item: &CardItem,
    card_rect: Rect,
    hovered_id: Option<&str>,
    hovered_part: Option<HitPart>,
    is_zh: bool,
) {
    let p = memo_palette(item.memo_color_idx);
    let rr = d2d_rrect(card_rect, 12.0);

    // 1. Paper body gradient & border
    if let Some(bg) = make_linear_brush(
        rt,
        pt2(card_rect.left, card_rect.top),
        pt2(card_rect.left, card_rect.bottom),
        &[(0.0, col_rgba(p.bg_top)), (1.0, col_rgba(p.bg_bot))],
    ) {
        rt.FillRoundedRectangle(&rr, &bg);
    }
    solid.SetColor(&col_rgba(p.border));
    rt.DrawRoundedRectangle(&rr, solid, 0.95, None);

    // 2. Dog-ear Fold at Bottom-Right
    let fold_size = 11.0;
    let br_x = card_rect.right;
    let br_y = card_rect.bottom;
    if let Ok(fold_path) = d2d.CreatePathGeometry() {
        if let Ok(sink) = fold_path.Open() {
            sink.BeginFigure(
                pt2(br_x - fold_size, br_y),
                windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_BEGIN_FILLED,
            );
            sink.AddLine(pt2(br_x, br_y - fold_size));
            sink.AddLine(pt2(br_x - fold_size, br_y - fold_size));
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            let _ = sink.Close();
        }
        solid.SetColor(&col_rgba(p.fold));
        rt.FillGeometry(&fold_path, solid, None);
        solid.SetColor(&col_rgba(p.border));
        rt.DrawGeometry(&fold_path, solid, 0.75, None);
    }

    // 3. Header: small memo icon + label ("便签" or "已贴桌面") + action buttons
    let same_card = hovered_id == Some(item.id.as_str());
    let (pin_rect, copy_rect, _) = get_memo_header_buttons(card_rect);

    if item.memo_pinned {
        solid.SetColor(&col_rgba(p.accent));
        icons::draw_icon_pin(
            d2d,
            rt,
            solid,
            round_cap,
            card_rect.left + 13.0,
            card_rect.top + 11.5,
            9.5,
            true,
        );
    } else {
        solid.SetColor(&col_rgba(p.accent));
        icons::draw_icon_note(
            rt,
            solid,
            round_cap,
            card_rect.left + 13.0,
            card_rect.top + 11.5,
            9.5,
        );
    }

    let hdr_lbl = if item.memo_pinned {
        if is_zh { "已贴桌面" } else { "Pinned" }
    } else if is_zh {
        "便签"
    } else {
        "Note"
    };
    let hdr_rect = Rect::from_xywh(
        card_rect.left + 21.0,
        card_rect.top + 3.0,
        (pin_rect.left - (card_rect.left + 23.0)).max(36.0),
        18.0,
    );
    solid.SetColor(&if item.memo_pinned {
        col_rgba(p.accent)
    } else {
        col_rgba(p.subtext)
    });
    rt.DrawText(
        &to_wide(hdr_lbl),
        &formats.card_header,
        &d2d_rect(hdr_rect),
        solid,
        D2D1_DRAW_TEXT_OPTIONS_CLIP,
        Default::default(),
    );

    if item.hovered || item.memo_pinned {
        let is_pin_hov = same_card && hovered_part == Some(HitPart::MemoBtnPin);
        if is_pin_hov || item.memo_pinned {
            let pr = d2d_rrect(pin_rect, 4.0);
            solid.SetColor(&if is_pin_hov {
                col(0, 0, 0, 22)
            } else {
                col(p.accent.r, p.accent.g, p.accent.b, 28)
            });
            rt.FillRoundedRectangle(&pr, solid);
        }
        solid.SetColor(&if item.memo_pinned || is_pin_hov {
            col_rgba(p.accent)
        } else {
            col_rgba(p.subtext)
        });
        icons::draw_icon_pin(
            d2d,
            rt,
            solid,
            round_cap,
            pin_rect.center_x(),
            pin_rect.center_y(),
            9.5,
            item.memo_pinned,
        );
    }

    if item.hovered {
        let is_cp_hov = same_card && hovered_part == Some(HitPart::MemoBtnCopy);
        if is_cp_hov {
            solid.SetColor(&col(0, 0, 0, 22));
            rt.FillRoundedRectangle(&d2d_rrect(copy_rect, 4.0), solid);
        }
        solid.SetColor(&if is_cp_hov {
            col_rgba(p.text)
        } else {
            col_rgba(p.subtext)
        });
        icons::draw_icon_copy(
            d2d,
            rt,
            solid,
            round_cap,
            copy_rect.center_x(),
            copy_rect.center_y(),
            9.5,
        );
    }

    // Header divider line
    solid.SetColor(&col_rgba(p.border));
    rt.DrawLine(
        pt2(card_rect.left + 6.0, card_rect.top + 23.0),
        pt2(card_rect.right - 6.0, card_rect.top + 23.0),
        solid,
        0.6,
        None,
    );

    // 4. Memo Body Lines (mixed plain text + interactive checkboxes)
    let body = get_memo_body_rect(card_rect);
    let lines = parse_memo_lines(&item.memo_content);
    let has_visible_content = lines
        .iter()
        .any(|l| !l.text.is_empty() || matches!(l.kind, MemoLineKind::Todo { .. }));

    if !has_visible_content {
        solid.SetColor(&col_rgba(p.subtext));
        let empty_lbl = if is_zh { "点击输入内容..." } else { "Click to write..." };
        rt.DrawText(
            &to_wide(empty_lbl),
            &formats.memo_body,
            &d2d_rect(Rect::from_xywh(body.left, body.top, body.width(), MEMO_ROW_HEIGHT)),
            solid,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            Default::default(),
        );
        return;
    }

    let max_rows = (body.height() / MEMO_ROW_HEIGHT).floor().max(1.0) as usize;
    let clip_rect = D2D_RECT_F {
        left: body.left - 2.0,
        top: body.top,
        right: body.right + 2.0,
        bottom: body.bottom,
    };
    rt.PushAxisAlignedClip(&clip_rect, D2D1_ANTIALIAS_MODE_ALIASED);

    for (vis_idx, line) in lines.iter().take(max_rows).enumerate() {
        let row_y = body.top + (vis_idx as f32) * MEMO_ROW_HEIGHT;
        match line.kind {
            MemoLineKind::Todo { checked } => {
                let box_sz = 10.5;
                let bx = body.left + 1.0;
                let by = row_y + (MEMO_ROW_HEIGHT - box_sz) * 0.5;
                let box_rect = Rect::from_xywh(bx, by, box_sz, box_sz);
                let box_rr = d2d_rrect(box_rect, 2.5);
                let is_chk_hov =
                    same_card && item.hovered_memo_check_line == Some(line.line_idx);

                if checked {
                    solid.SetColor(&col(46, 155, 82, 240));
                    rt.FillRoundedRectangle(&box_rr, solid);
                    solid.SetColor(&col(255, 255, 255, 255));
                    icons::draw_icon_check(
                        rt,
                        solid,
                        round_cap,
                        box_rect.center_x(),
                        box_rect.center_y(),
                        7.0,
                        1.4,
                    );
                } else {
                    if is_chk_hov {
                        solid.SetColor(&col(p.accent.r, p.accent.g, p.accent.b, 30));
                        rt.FillRoundedRectangle(&box_rr, solid);
                    }
                    solid.SetColor(&if is_chk_hov {
                        col_rgba(p.accent)
                    } else {
                        col_rgba(p.subtext)
                    });
                    rt.DrawRoundedRectangle(&box_rr, solid, 1.1, None);
                }

                let text_x = bx + box_sz + 5.5;
                let text_w = (body.right - text_x).max(20.0);
                let text_rect = Rect::from_xywh(text_x, row_y, text_w, MEMO_ROW_HEIGHT);
                solid.SetColor(&if checked {
                    col_rgba(p.subtext)
                } else {
                    col_rgba(p.text)
                });
                let wtxt = to_wide(&line.text);
                if let Ok(tl) = dwrite.CreateTextLayout(&wtxt, &formats.memo_body, text_w, MEMO_ROW_HEIGHT) {
                    rt.DrawTextLayout(
                        pt2(text_x, row_y),
                        &tl,
                        solid,
                        D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                    if checked && !line.text.is_empty() {
                        let mut m = Default::default();
                        if tl.GetMetrics(&mut m).is_ok() {
                            let strike_w = m.width.min(text_w);
                            let mid_y = text_rect.center_y() + 0.5;
                            rt.DrawLine(
                                pt2(text_x, mid_y),
                                pt2(text_x + strike_w, mid_y),
                                solid,
                                0.9,
                                None,
                            );
                        }
                    }
                } else {
                    rt.DrawText(
                        &wtxt,
                        &formats.memo_body,
                        &d2d_rect(text_rect),
                        solid,
                        D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        Default::default(),
                    );
                }
            }
            MemoLineKind::Plain => {
                if !line.text.is_empty() {
                    let is_title = vis_idx == 0;
                    let fmt = if is_title {
                        &formats.memo_title
                    } else {
                        &formats.memo_body
                    };
                    let text_rect = Rect::from_xywh(body.left, row_y, body.width(), MEMO_ROW_HEIGHT);
                    solid.SetColor(&col_rgba(p.text));
                    rt.DrawText(
                        &to_wide(&line.text),
                        fmt,
                        &d2d_rect(text_rect),
                        solid,
                        D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        Default::default(),
                    );
                }
            }
        }
    }

    rt.PopAxisAlignedClip();

    if lines.len() > max_rows {
        let more_txt = format!("+{}...", lines.len() - max_rows);
        let more_rect = Rect::from_xywh(body.left, card_rect.bottom - 14.0, 48.0, 12.0);
        solid.SetColor(&col_rgba(p.subtext));
        rt.DrawText(
            &to_wide(&more_txt),
            &formats.btn_lead,
            &d2d_rect(more_rect),
            solid,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            Default::default(),
        );
    }
}

#[cfg(test)]
pub fn copy_surface_pbgra(renderer: &Renderer) -> Option<(u32, u32, Vec<u8>)> {
    let surf = renderer.surface.as_ref()?;
    let w = surf.width_px as u32;
    let h = surf.height_px as u32;
    let len = (w * h * 4) as usize;
    let bytes = unsafe { std::slice::from_raw_parts(surf.bits, len).to_vec() };
    Some((w, h, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::imaging::encode_bgra_buffer_to_png;
    use crate::model::{now_unix_secs, ThumbBitmap};
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    fn make_sample_thumb(r: u8, g: u8, b: u8) -> ThumbBitmap {
        let w = 136u32;
        let h = 92u32;
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                let grad = (y as f32 / h as f32 * 50.0) as u8;
                bgra[idx] = b.saturating_add(grad);
                bgra[idx + 1] = g.saturating_add(grad / 2);
                bgra[idx + 2] = r;
                bgra[idx + 3] = 255;
            }
        }
        ThumbBitmap { width: w, height: h, bgra }
    }

    #[test]
    #[ignore]
    fn visual_smoke_render() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let mut renderer = Renderer::new().unwrap();
        renderer.ensure_surface(1920, 360, 96.0).unwrap();

        let mut line = LineState::default();
        let m0 = line.add_memo("今日待办\n☐ 发给客户确认\n☑ 更新版本号\n☐ 检查部署日志".to_string(), 0);
        let m1 = line.add_memo("常用命令\ncargo test\nCtrl+Alt+N 新建".to_string(), 1);
        for m in &mut line.memos {
            m.swing = 0.0;
        }
        let _ = line.set_memo_pinned(&m1, true);
        line.memos.iter_mut().find(|m| m.id == m0).unwrap().hovered = true;

        for i in 1..=14 {
            let txt = if i == 13 {
                "https://github.com/xscanzm/ClipLine".to_string()
            } else if i == 14 {
                "会议纪要：今天下午三点同步 ClipLine v2.0 原生版验收 🎉".to_string()
            } else {
                format!("剪贴文本条目 #{i} - 支持中文、Emoji 🚀 与超长单行省略号测试效果")
            };
            line.hang_text(&txt);
        }
        // Reset initial swing so cards look crisp in preview
        line.note_card_1.swing = 0.0;
        line.note_card_2.swing = 0.0;
        line.note_card_1.multi_select_mode = true;
        let sid0 = line.note_card_1.snippets[0].id.clone();
        let sid2 = line.note_card_1.snippets[2].id.clone();
        line.note_card_1.toggle_select_snippet(&sid0);
        line.note_card_1.toggle_select_snippet(&sid2);
        line.note_card_2.copied_row_idx = Some(1);
        line.note_card_2.copied_row_time = now_unix_secs();

        for (i, (r, g, b)) in [(50, 120, 220), (220, 95, 110), (45, 175, 130)].into_iter().enumerate() {
            let p = std::path::PathBuf::from(format!(r"C:\tmp\smoke_{i}.png"));
            let _ = line.hang_screenshot(p, make_sample_thumb(r, g, b), 136.0, 92.0);
        }
        for s in &mut line.screenshots {
            s.swing = 0.0;
        }
        line.screenshots[0].selected = true;
        line.screenshots[1].hovered = true;
        line.screenshots[2].copied_time = now_unix_secs();

        let now = now_unix_secs();
        renderer
            .render(&line, 0.0, true, Some(&line.screenshots[1].id), Some(HitPart::Card), now)
            .unwrap();

        let (w, h, pbgra) = copy_surface_pbgra(&renderer).unwrap();
        // Composite over dark desktop backdrop so semi-transparent shadows & glass cards are clearly visible
        let mut composited = vec![0u8; pbgra.len()];
        for i in (0..pbgra.len()).step_by(4) {
            let b = pbgra[i] as f32 / 255.0;
            let g = pbgra[i + 1] as f32 / 255.0;
            let r = pbgra[i + 2] as f32 / 255.0;
            let a = pbgra[i + 3] as f32 / 255.0;
            let bg_b = 54.0 / 255.0;
            let bg_g = 42.0 / 255.0;
            let bg_r = 34.0 / 255.0;
            composited[i] = ((b + bg_b * (1.0 - a)) * 255.0).clamp(0.0, 255.0) as u8;
            composited[i + 1] = ((g + bg_g * (1.0 - a)) * 255.0).clamp(0.0, 255.0) as u8;
            composited[i + 2] = ((r + bg_r * (1.0 - a)) * 255.0).clamp(0.0, 255.0) as u8;
            composited[i + 3] = 255;
        }

        let png = encode_bgra_buffer_to_png(w, h, &composited).unwrap();
        let out = std::env::temp_dir().join("clipline_preview.png");
        std::fs::write(&out, &png).unwrap();
        println!("Preview written to: {}", out.display());

        // Also render 2x DPI (192 DPI) zoomed crop around capsules, badges & note buttons for crispness check
        renderer.ensure_surface(1920 * 2, 360 * 2, 192.0).unwrap();
        renderer
            .render(&line, 0.0, true, Some(&line.screenshots[1].id), Some(HitPart::ShotCapsuleCopy), now)
            .unwrap();
        let (zw, zh, z_pbgra) = copy_surface_pbgra(&renderer).unwrap();
        // Crop central region: x in [1250..2650], y in [0..720] -> 1400x720
        let cx0 = 1200u32.min(zw);
        let cw = 1500u32.min(zw - cx0);
        let ch = zh;
        let mut z_crop = vec![0u8; (cw * ch * 4) as usize];
        for row in 0..ch {
            for col_x in 0..cw {
                let s_idx = ((row * zw + cx0 + col_x) * 4) as usize;
                let d_idx = ((row * cw + col_x) * 4) as usize;
                let b = z_pbgra[s_idx] as f32 / 255.0;
                let g = z_pbgra[s_idx + 1] as f32 / 255.0;
                let r = z_pbgra[s_idx + 2] as f32 / 255.0;
                let a = z_pbgra[s_idx + 3] as f32 / 255.0;
                // Light frosted backdrop to inspect white capsules & subtle shadows
                let bg_b = 225.0 / 255.0;
                let bg_g = 216.0 / 255.0;
                let bg_r = 205.0 / 255.0;
                z_crop[d_idx] = ((b + bg_b * (1.0 - a)) * 255.0).clamp(0.0, 255.0) as u8;
                z_crop[d_idx + 1] = ((g + bg_g * (1.0 - a)) * 255.0).clamp(0.0, 255.0) as u8;
                z_crop[d_idx + 2] = ((r + bg_r * (1.0 - a)) * 255.0).clamp(0.0, 255.0) as u8;
                z_crop[d_idx + 3] = 255;
            }
        }
        let z_png = encode_bgra_buffer_to_png(cw, ch, &z_crop).unwrap();
        let z_out = std::env::temp_dir().join("clipline_preview_zoom.png");
        std::fs::write(&z_out, &z_png).unwrap();
        println!("Zoom preview written to: {}", z_out.display());

        unsafe {
            CoUninitialize();
        }
    }

    #[test]
    #[ignore]
    fn bench_release_perf() {
        use std::time::Instant;
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let dir = std::env::temp_dir().join(format!("clipline_bench_rust_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut paths = Vec::new();
        let raw_1080p = vec![160u8; 1920 * 1080 * 4];
        let png_1080p = encode_bgra_buffer_to_png(1920, 1080, &raw_1080p).unwrap();
        for i in 0..10 {
            let p = dir.join(format!("s{i}.png"));
            std::fs::write(&p, &png_1080p).unwrap();
            paths.push(p);
        }

        let t_thumb0 = Instant::now();
        let (thumb0, pw0, ph0) = crate::imaging::load_thumbnail_from_file(&paths[0]).unwrap();
        let t_thumb_ms = t_thumb0.elapsed().as_secs_f64() * 1000.0;

        let mut line = LineState::default();
        for p in &paths {
            let _ = line.hang_screenshot(p.clone(), thumb0.clone(), pw0, ph0);
        }
        for i in 0..20 {
            line.hang_text(&format!("Sample snippet #{i} https://example.com/path/{i}"));
        }

        let mut renderer = Renderer::new().unwrap();
        renderer.ensure_surface(1920, 360, 96.0).unwrap();
        let now = now_unix_secs();

        // Warmup 1 frame + measure 20 frames
        renderer.render(&line, 0.0, true, None, None, now).unwrap();
        let mut frame_ms = Vec::with_capacity(20);
        for _ in 0..20 {
            let t0 = Instant::now();
            renderer.render(&line, 0.0, true, None, None, now).unwrap();
            frame_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
        let avg_ms = frame_ms.iter().sum::<f64>() / frame_ms.len() as f64;
        let min_ms = frame_ms.iter().copied().fold(f64::INFINITY, f64::min);

        let ts0 = Instant::now();
        let (st_png, _) = crate::imaging::stitch_images_vertically(&paths[..5], 1080, 20, 24, 12.0).unwrap();
        let stitch_ms = ts0.elapsed().as_secs_f64() * 1000.0;

        println!(
            "BENCH_RUST: thumb_1080p={t_thumb_ms:.2}ms render_avg={avg_ms:.2}ms render_min={min_ms:.2}ms stitch_5x1080p={stitch_ms:.2}ms stitched_bytes={}",
            st_png.len()
        );

        let _ = std::fs::remove_dir_all(&dir);
        unsafe {
            CoUninitialize();
        }
    }

    #[test]
    fn layered_window_move_updates_rect() {
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GetWindowRect, WS_EX_LAYERED, WS_EX_NOACTIVATE,
            WS_EX_TOOLWINDOW, WS_POPUP,
        };

        unsafe {
            let hinst = GetModuleHandleW(None).unwrap();
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
                w!("STATIC"),
                w!("ClipLineMoveTest"),
                WS_POPUP,
                0,
                -360,
                64,
                64,
                None,
                None,
                hinst,
                None,
            )
            .unwrap();

            let mut renderer = Renderer::new().unwrap();
            renderer.ensure_surface(64, 64, 96.0).unwrap();
            renderer.present_layered(hwnd, 0, -360);

            let mut r1 = RECT::default();
            GetWindowRect(hwnd, &mut r1).unwrap();
            assert_eq!(r1.top, -360);

            renderer.move_layered(hwnd, 0, 0);
            let mut r2 = RECT::default();
            GetWindowRect(hwnd, &mut r2).unwrap();
            assert_eq!(r2.top, 0, "move_layered must relocate WS_EX_LAYERED window");

            let _ = DestroyWindow(hwnd);
        }
    }
}
