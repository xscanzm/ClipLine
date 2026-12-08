use windows::core::w;
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, ID2D1Factory, ID2D1GeometrySink, ID2D1LinearGradientBrush,
    ID2D1PathGeometry, ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_ARC_SEGMENT,
    D2D1_ARC_SIZE_SMALL, D2D1_BRUSH_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_ROUNDED_RECT, D2D1_SWEEP_DIRECTION_CLOCKWISE,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};

use crate::layout::{Mat2D, Rect};
use crate::model::{PaperPalette, Rgba, UiTheme};
use crate::win::to_wide;

#[inline]
pub fn col(r: u8, g: u8, b: u8, a: u8) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a: a as f32 / 255.0 }
}
pub unsafe fn build_path(d2d: &ID2D1Factory, f: impl FnOnce(&ID2D1GeometrySink)) -> Option<ID2D1PathGeometry> {
    let path = d2d.CreatePathGeometry().ok()?;
    if let Ok(sink) = path.Open() { f(&sink); let _ = sink.Close(); }
    Some(path)
}
#[inline] pub fn col_rgba(c: Rgba) -> D2D1_COLOR_F { col(c.r, c.g, c.b, c.a) }
#[inline] pub fn pt2(x: f32, y: f32) -> D2D_POINT_2F { D2D_POINT_2F { x, y } }
#[inline] pub fn d2d_rect(r: Rect) -> D2D_RECT_F { D2D_RECT_F { left: r.left, top: r.top, right: r.right, bottom: r.bottom } }
#[inline] pub fn d2d_rrect(r: Rect, rx: f32) -> D2D1_ROUNDED_RECT { D2D1_ROUNDED_RECT { rect: d2d_rect(r), radiusX: rx, radiusY: rx } }
#[inline] pub fn to_d2d_matrix(m: Mat2D) -> Matrix3x2 { Matrix3x2 { M11: m.m11, M12: m.m12, M21: m.m21, M22: m.m22, M31: m.dx, M32: m.dy } }

pub struct TextFormats {
    pub hint: IDWriteTextFormat,
    pub badge: IDWriteTextFormat,
    pub capsule: IDWriteTextFormat,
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

impl TextFormats {
    pub fn new(dwrite: &IDWriteFactory) -> windows::core::Result<Self> {
        unsafe {
            let mk = |pt: f32, weight: DWRITE_FONT_WEIGHT, align: DWRITE_TEXT_ALIGNMENT, ellipsis: bool| -> windows::core::Result<IDWriteTextFormat> {
                let fmt = dwrite.CreateTextFormat(w!("Segoe UI"), None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, pt * 96.0 / 72.0, w!("zh-CN"))?;
                fmt.SetTextAlignment(align)?;
                fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                if ellipsis {
                    let sign = dwrite.CreateEllipsisTrimmingSign(&fmt)?;
                    fmt.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, &sign)?;
                }
                Ok(fmt)
            };
            let (l, c, tr) = (DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_TRAILING);
            Ok(Self {
                hint: mk(10.0, DWRITE_FONT_WEIGHT_MEDIUM, c, false)?,
                badge: mk(9.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, l, false)?,
                capsule: mk(8.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, l, false)?,
                btn: mk(7.0, DWRITE_FONT_WEIGHT_MEDIUM, c, false)?,
                btn_lead: mk(7.0, DWRITE_FONT_WEIGHT_MEDIUM, l, false)?,
                card_header: mk(7.2, DWRITE_FONT_WEIGHT_SEMI_BOLD, l, false)?,
                memo_title: mk(8.6, DWRITE_FONT_WEIGHT_SEMI_BOLD, l, true)?,
                memo_body: mk(8.0, DWRITE_FONT_WEIGHT_NORMAL, l, true)?,
                row: mk(8.0, DWRITE_FONT_WEIGHT_NORMAL, l, true)?,
                row_bold: mk(8.0, DWRITE_FONT_WEIGHT_BOLD, l, false)?,
                row_cop: mk(7.0, DWRITE_FONT_WEIGHT_BOLD, c, false)?,
                time: mk(7.0, DWRITE_FONT_WEIGHT_NORMAL, tr, false)?,
            })
        }
    }
}

pub struct DrawCtx<'a> {
    pub d2d: &'a ID2D1Factory,
    pub dwrite: &'a IDWriteFactory,
    pub rt: &'a ID2D1DCRenderTarget,
    pub solid: &'a ID2D1SolidColorBrush,
    pub round_cap: &'a ID2D1StrokeStyle,
    pub formats: &'a TextFormats,
    pub theme: &'a UiTheme,
}

impl<'a> DrawCtx<'a> {
    pub unsafe fn fill_rrect(&self, r: Rect, rx: f32, c: Rgba) {
        self.solid.SetColor(&col_rgba(c));
        self.rt.FillRoundedRectangle(&d2d_rrect(r, rx), self.solid);
    }

    pub unsafe fn stroke_rrect(&self, r: Rect, rx: f32, c: Rgba, width: f32) {
        self.solid.SetColor(&col_rgba(c));
        self.rt.DrawRoundedRectangle(&d2d_rrect(r, rx), self.solid, width, None);
    }

    pub unsafe fn fill_ellipse(&self, cx: f32, cy: f32, rx: f32, ry: f32, c: Rgba) {
        self.solid.SetColor(&col_rgba(c));
        self.rt.FillEllipse(&D2D1_ELLIPSE { point: pt2(cx, cy), radiusX: rx, radiusY: ry }, self.solid);
    }

    pub unsafe fn stroke_ellipse(&self, cx: f32, cy: f32, rx: f32, ry: f32, c: Rgba, width: f32) {
        self.solid.SetColor(&col_rgba(c));
        self.rt.DrawEllipse(&D2D1_ELLIPSE { point: pt2(cx, cy), radiusX: rx, radiusY: ry }, self.solid, width, None);
    }

    pub unsafe fn linear_brush(&self, p0: D2D_POINT_2F, p1: D2D_POINT_2F, stops: &[(f32, D2D1_COLOR_F)]) -> Option<ID2D1LinearGradientBrush> {
        let d2d_stops: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|&(position, color)| D2D1_GRADIENT_STOP { position, color }).collect();
        let sc = self.rt.CreateGradientStopCollection(&d2d_stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?;
        self.rt.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: p0, endPoint: p1 }, Some(&D2D1_BRUSH_PROPERTIES { opacity: 1.0, transform: Matrix3x2::identity() }), &sc).ok()
    }

    pub unsafe fn draw_text(&self, text: &str, fmt: &IDWriteTextFormat, r: Rect, c: Rgba, color_font: bool) {
        self.solid.SetColor(&col_rgba(c));
        let opts = if color_font { D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_CLIP } else { D2D1_DRAW_TEXT_OPTIONS_CLIP };
        self.rt.DrawText(&to_wide(text), fmt, &d2d_rect(r), self.solid, opts, Default::default());
    }

    pub unsafe fn measure_text(&self, text: &str, fmt: &IDWriteTextFormat, max_w: f32, max_h: f32) -> (Option<IDWriteTextLayout>, f32, f32) {
        let wtxt = to_wide(text);
        let Ok(tl) = self.dwrite.CreateTextLayout(&wtxt, fmt, max_w, max_h) else { return (None, 0.0, 0.0) };
        let mut m = Default::default();
        if tl.GetMetrics(&mut m).is_ok() { (Some(tl), m.widthIncludingTrailingWhitespace, m.height) } else { (None, 0.0, 0.0) }
    }

    pub unsafe fn draw_icon_text(&self, bounds: Rect, fmt: &IDWriteTextFormat, icon_text: (Icon, f32, f32, &str), c: Rgba) {
        let (icon, icon_size, gap, text) = icon_text;
        let (Some(tl), tw, _) = self.measure_text(text, fmt, bounds.width().max(240.0), bounds.height().max(24.0)) else { return };
        let sx = bounds.center_x() - (icon_size + gap + tw) * 0.5;
        draw_icon(self, icon, sx + icon_size * 0.5, bounds.center_y(), icon_size, c);
        self.solid.SetColor(&col_rgba(c));
        self.rt.DrawTextLayout(pt2(sx + icon_size + gap, bounds.top), &tl, self.solid, D2D1_DRAW_TEXT_OPTIONS_NONE);
    }

    /// 3-pass soft realistic physical shadow (ambient + key + contact) modulated by hover_t
    pub unsafe fn draw_card_shadow(&self, rect: Rect, radius: f32, hover_t: f32) {
        let base_a = if self.theme.dark { 1.4 } else { 1.0 };
        let h = hover_t.clamp(0.0, 1.0);
        let (ay, apad, ky) = (6.0 + 4.0 * h, 2.0 + 1.5 * h, 3.0 + 2.5 * h);
        self.fill_rrect(rect.adjusted(-apad, ay, apad, ay + apad), radius + apad, Rgba::new(0, 0, 0, ((16.0 + 10.0 * h) * base_a).min(110.0) as u8));
        self.fill_rrect(rect.adjusted(-0.5, ky, 0.5, ky + 0.5), radius, Rgba::new(0, 0, 0, ((22.0 + 14.0 * h) * base_a).min(130.0) as u8));
        self.fill_rrect(rect.adjusted(0.0, 1.0, 0.0, 1.0), radius, Rgba::new(0, 0, 0, ((24.0 + 8.0 * h) * base_a).min(120.0) as u8));
    }

    pub unsafe fn draw_capsule_shell(&self, tot: Rect, hovered: bool, alpha: f32) {
        let (rad, a) = (tot.height() * 0.5, alpha.clamp(0.0, 1.0));
        self.fill_rrect(tot.adjusted(0.0, 3.0, 0.0, 3.0), rad, Rgba::new(0, 0, 0, (22.0 * a) as u8));
        self.fill_rrect(tot.adjusted(0.0, 1.0, 0.0, 1.0), rad, Rgba::new(0, 0, 0, (26.0 * a) as u8));
        let (bg, bd) = if hovered { (self.theme.capsule_bg_hover, self.theme.capsule_border_hover) } else { (self.theme.capsule_bg, self.theme.capsule_border) };
        self.fill_rrect(tot, rad, bg.with_alpha((bg.a as f32 * a) as u8));
        self.stroke_rrect(tot, rad, bd.with_alpha((bd.a as f32 * a) as u8), 0.85);
    }

    /// Paper body + inner-clipped dog-ear fold so the corner stays flush with the 12px border radius.
    pub unsafe fn draw_paper_shell(&self, rect: Rect, paper: &PaperPalette) {
        let rad = 12.0;
        if let Some(bg) = self.linear_brush(pt2(rect.left, rect.top), pt2(rect.left, rect.bottom), &[(0.0, col_rgba(paper.bg_top)), (1.0, col_rgba(paper.bg_bot))]) {
            self.rt.FillRoundedRectangle(&d2d_rrect(rect, rad), &bg);
        }
        let (br_x, br_y) = (rect.right, rect.bottom);
        let (p_start, p_end, p_crease) = (pt2(br_x - rad, br_y), pt2(br_x, br_y - rad), pt2(br_x - rad + 2.0, br_y - rad + 2.0));
        if let Some(path) = build_path(self.d2d, |sink| {
            sink.BeginFigure(p_start, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddArc(&D2D1_ARC_SEGMENT { point: p_end, size: D2D_SIZE_F { width: rad, height: rad }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE, arcSize: D2D1_ARC_SIZE_SMALL });
            sink.AddLine(p_crease); sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        }) {
            self.solid.SetColor(&col_rgba(paper.fold)); self.rt.FillGeometry(&path, self.solid, None);
            self.solid.SetColor(&col_rgba(paper.border));
            self.rt.DrawLine(p_start, p_crease, self.solid, 0.75, Some(self.round_cap));
            self.rt.DrawLine(p_crease, p_end, self.solid, 0.75, Some(self.round_cap));
        }
        self.stroke_rrect(rect, rad, paper.border, 0.95);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon { Copy, StitchV, StitchH, CheckSquare, Check, Close, Plus, Note, Pin(bool), Search, Star(bool), Ocr, Undo, ChevronLeft, ChevronRight, Eye }

enum Prim {
    L(f32, f32, f32, f32, f32),       // x0, y0, x1, y1, width_mul (normalized to center +/-0.5)
    R(f32, f32, f32, f32, f32),       // x, y, w, h, rx
    E(f32, f32, f32, f32, bool),      // cx, cy, rx, ry, fill
}

unsafe fn run_prims(ctx: &DrawCtx<'_>, cx: f32, cy: f32, sz: f32, sw: f32, list: &[Prim]) {
    for p in list {
        match *p {
            Prim::L(x0, y0, x1, y1, wm) => ctx.rt.DrawLine(pt2(cx + x0 * sz, cy + y0 * sz), pt2(cx + x1 * sz, cy + y1 * sz), ctx.solid, sw * wm, Some(ctx.round_cap)),
            Prim::R(x, y, w, h, r) => ctx.rt.DrawRoundedRectangle(&d2d_rrect(Rect::from_xywh(cx + x * sz, cy + y * sz, w * sz, h * sz), r * sz), ctx.solid, sw, Some(ctx.round_cap)),
            Prim::E(x, y, rx, ry, fill) => {
                let el = D2D1_ELLIPSE { point: pt2(cx + x * sz, cy + y * sz), radiusX: rx * sz, radiusY: ry * sz };
                if fill { ctx.rt.FillEllipse(&el, ctx.solid); } else { ctx.rt.DrawEllipse(&el, ctx.solid, sw, Some(ctx.round_cap)); }
            }
        }
    }
}

pub unsafe fn draw_icon(ctx: &DrawCtx<'_>, icon: Icon, cx: f32, cy: f32, size: f32, color: Rgba) {
    let (rt, b, st) = (ctx.rt, ctx.solid, ctx.round_cap);
    b.SetColor(&col_rgba(color));
    let sw = (size * 0.12).max(1.1);
    match icon {
        Icon::StitchV => run_prims(ctx, cx, cy, size, sw, &[Prim::R(-0.42, -0.45, 0.84, 0.37, 0.12), Prim::R(-0.42, 0.08, 0.84, 0.37, 0.12)]),
        Icon::StitchH => run_prims(ctx, cx, cy, size, sw, &[Prim::R(-0.45, -0.42, 0.37, 0.84, 0.12), Prim::R(0.08, -0.42, 0.37, 0.84, 0.12)]),
        Icon::CheckSquare => run_prims(ctx, cx, cy, size, sw, &[Prim::R(-0.43, -0.43, 0.86, 0.86, 0.20), Prim::L(-0.20, 0.02, -0.04, 0.18, 1.0), Prim::L(-0.04, 0.18, 0.22, -0.14, 1.0)]),
        Icon::Check => run_prims(ctx, cx, cy, size, sw, &[Prim::L(-0.34, 0.03, -0.08, 0.29, 1.15), Prim::L(-0.08, 0.29, 0.36, -0.26, 1.15)]),
        Icon::Close => run_prims(ctx, cx, cy, size, sw, &[Prim::L(-0.42, -0.42, 0.42, 0.42, 1.15), Prim::L(-0.42, 0.42, 0.42, -0.42, 1.15)]),
        Icon::Plus => run_prims(ctx, cx, cy, size, sw, &[Prim::L(-0.44, 0.0, 0.44, 0.0, 1.15), Prim::L(0.0, -0.44, 0.0, 0.44, 1.15)]),
        Icon::Note => run_prims(ctx, cx, cy, size, sw, &[Prim::R(-0.44, -0.44, 0.88, 0.88, 0.16), Prim::L(-0.24, -0.12, 0.24, -0.12, 0.9), Prim::L(-0.24, 0.14, 0.12, 0.14, 0.9)]),
        Icon::Search => run_prims(ctx, cx, cy, size, sw, &[Prim::E(-0.08, -0.08, 0.30, 0.30, false), Prim::L(0.136, 0.136, 0.38, 0.38, 1.1)]),
        Icon::ChevronLeft => run_prims(ctx, cx, cy, size, sw, &[Prim::L(0.16, -0.28, -0.16, 0.0, 1.15), Prim::L(-0.16, 0.0, 0.16, 0.28, 1.15)]),
        Icon::ChevronRight => run_prims(ctx, cx, cy, size, sw, &[Prim::L(-0.16, -0.28, 0.16, 0.0, 1.15), Prim::L(0.16, 0.0, -0.16, 0.28, 1.15)]),
        Icon::Eye => run_prims(ctx, cx, cy, size, sw, &[Prim::E(0.0, 0.0, 0.44, 0.26, false), Prim::E(0.0, 0.0, 0.14, 0.14, true)]),
        Icon::Ocr => run_prims(ctx, cx, cy, size, sw, &[
            Prim::L(-0.40, -0.22, -0.40, -0.40, 1.0), Prim::L(-0.40, -0.40, -0.22, -0.40, 1.0),
            Prim::L(0.22, -0.40, 0.40, -0.40, 1.0),   Prim::L(0.40, -0.40, 0.40, -0.22, 1.0),
            Prim::L(-0.40, 0.22, -0.40, 0.40, 1.0),   Prim::L(-0.40, 0.40, -0.22, 0.40, 1.0),
            Prim::L(0.22, 0.40, 0.40, 0.40, 1.0),     Prim::L(0.40, 0.40, 0.40, 0.22, 1.0),
            Prim::L(-0.18, -0.12, 0.18, -0.12, 1.0),  Prim::L(0.0, -0.12, 0.0, 0.20, 1.0),
        ]),
        Icon::Copy => {
            run_prims(ctx, cx, cy, size, sw, &[Prim::R(-0.20, -0.20, 0.64, 0.64, 0.14)]);
            let (l, tp, r) = (cx - 0.44 * size, cy - 0.44 * size, 0.14 * size);
            if let Some(path) = build_path(ctx.d2d, |sink| {
                sink.BeginFigure(pt2(l + r, cy + 0.16 * size), D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddLine(pt2(l, cy + 0.16 * size)); sink.AddLine(pt2(l, tp + r));
                sink.AddArc(&D2D1_ARC_SEGMENT { point: pt2(l + r, tp), size: D2D_SIZE_F { width: r, height: r }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE, arcSize: D2D1_ARC_SIZE_SMALL });
                sink.AddLine(pt2(cx + 0.16 * size, tp)); sink.AddLine(pt2(cx + 0.16 * size, tp + r));
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
            }) { rt.DrawGeometry(&path, b, sw, Some(st)); }
        }
        Icon::Pin(filled) => {
            if let Some(path) = build_path(ctx.d2d, |sink| {
                let (hw, bw) = (0.28 * size, 0.42 * size);
                sink.BeginFigure(pt2(cx - hw, cy - 0.38 * size), D2D1_FIGURE_BEGIN_HOLLOW);
                for (x, y) in [(cx + hw, cy - 0.38 * size), (cx + hw * 0.85, cy - 0.04 * size), (cx + bw, cy + 0.12 * size), (cx - bw, cy + 0.12 * size), (cx - hw * 0.85, cy - 0.04 * size)] { sink.AddLine(pt2(x, y)); }
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            }) { if filled { rt.FillGeometry(&path, b, None); } rt.DrawGeometry(&path, b, sw, Some(st)); }
            run_prims(ctx, cx, cy, size, sw, &[Prim::L(0.0, 0.12, 0.0, 0.44, 1.0)]);
        }
        Icon::Star(filled) => {
            if let Some(path) = build_path(ctx.d2d, |sink| {
                for i in 0..10 {
                    let ang = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
                    let r = if i % 2 == 0 { 0.46 } else { 0.20 } * size;
                    let p = pt2(cx + r * ang.cos(), cy + r * ang.sin());
                    if i == 0 { sink.BeginFigure(p, if filled { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW }); } else { sink.AddLine(p); }
                }
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            }) { if filled { rt.FillGeometry(&path, b, None); } rt.DrawGeometry(&path, b, sw * 0.9, Some(st)); }
        }
        Icon::Undo => {
            if let Some(path) = build_path(ctx.d2d, |sink| {
                sink.BeginFigure(pt2(cx - 0.28 * size, cy - 0.10 * size), D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddArc(&D2D1_ARC_SEGMENT { point: pt2(cx + 0.24 * size, cy + 0.26 * size), size: D2D_SIZE_F { width: 0.34 * size, height: 0.30 * size }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE, arcSize: D2D1_ARC_SIZE_SMALL });
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
            }) { rt.DrawGeometry(&path, b, sw, Some(st)); }
            run_prims(ctx, cx, cy, size, sw, &[Prim::L(-0.34, -0.10, -0.12, -0.30, 1.0), Prim::L(-0.34, -0.10, -0.12, 0.10, 1.0)]);
        }
    }
}
