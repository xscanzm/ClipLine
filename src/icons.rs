use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, ID2D1Factory, ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_ARC_SEGMENT,
    D2D1_ARC_SIZE_SMALL, D2D1_ROUNDED_RECT, D2D1_SWEEP_DIRECTION_CLOCKWISE,
};

#[inline]
fn pt2(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { x, y }
}

/// Crisp Lucide-style "Copy" (two overlapping sheets) centered at (cx, cy).
pub unsafe fn draw_icon_copy(
    d2d: &ID2D1Factory,
    rt: &ID2D1DCRenderTarget,
    brush: &ID2D1SolidColorBrush,
    stroke: &ID2D1StrokeStyle,
    cx: f32,
    cy: f32,
    size: f32,
) {
    let left = cx - size * 0.5;
    let top = cy - size * 0.5;
    let sw = (size * 0.115).max(1.15);

    // Front rounded rectangle (bottom-right)
    let f_left = left + 0.30 * size;
    let f_top = top + 0.30 * size;
    let f_w = 0.64 * size;
    let f_h = 0.64 * size;
    let r = 0.14 * size;
    let front_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: f_left,
            top: f_top,
            right: f_left + f_w,
            bottom: f_top + f_h,
        },
        radiusX: r,
        radiusY: r,
    };
    rt.DrawRoundedRectangle(&front_rr, brush, sw, Some(stroke));

    // Back sheet L-shape with rounded top-left corner, stopping cleanly before the front rect
    let b_left = left + 0.06 * size;
    let b_top = top + 0.06 * size;
    let b_end_y = top + 0.66 * size;
    let b_end_x = left + 0.66 * size;

    if let Ok(path) = d2d.CreatePathGeometry() {
        if let Ok(sink) = path.Open() {
            sink.BeginFigure(pt2(b_left + r, b_end_y), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddLine(pt2(b_left, b_end_y));
            sink.AddLine(pt2(b_left, b_top + r));
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: pt2(b_left + r, b_top),
                size: D2D_SIZE_F { width: r, height: r },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: D2D1_ARC_SIZE_SMALL,
            });
            sink.AddLine(pt2(b_end_x, b_top));
            sink.AddLine(pt2(b_end_x, b_top + r));
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            let _ = sink.Close();
        }
        rt.DrawGeometry(&path, brush, sw, Some(stroke));
    }
}

/// Crisp vertical-stitch (two stacked rounded frames) icon centered at (cx, cy).
pub unsafe fn draw_icon_stitch(
    rt: &ID2D1DCRenderTarget,
    brush: &ID2D1SolidColorBrush,
    stroke: &ID2D1StrokeStyle,
    cx: f32,
    cy: f32,
    size: f32,
) {
    let left = cx - size * 0.5;
    let top = cy - size * 0.5;
    let sw = (size * 0.115).max(1.15);

    let frame_w = 0.84 * size;
    let frame_h = 0.37 * size;
    let frame_x = left + 0.08 * size;
    let r = 0.12 * size;

    let top_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: frame_x,
            top: top + 0.05 * size,
            right: frame_x + frame_w,
            bottom: top + 0.05 * size + frame_h,
        },
        radiusX: r,
        radiusY: r,
    };
    let bot_top = top + size - 0.05 * size - frame_h;
    let bot_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: frame_x,
            top: bot_top,
            right: frame_x + frame_w,
            bottom: bot_top + frame_h,
        },
        radiusX: r,
        radiusY: r,
    };

    rt.DrawRoundedRectangle(&top_rr, brush, sw, Some(stroke));
    rt.DrawRoundedRectangle(&bot_rr, brush, sw, Some(stroke));
}

/// Crisp rounded square with a checkmark inside, centered at (cx, cy).
pub unsafe fn draw_icon_check_square(
    rt: &ID2D1DCRenderTarget,
    brush: &ID2D1SolidColorBrush,
    stroke: &ID2D1StrokeStyle,
    cx: f32,
    cy: f32,
    size: f32,
) {
    let half = 0.43 * size;
    let r = 0.20 * size;
    let sw = (size * 0.125).max(1.05);
    let box_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: cx - half,
            top: cy - half,
            right: cx + half,
            bottom: cy + half,
        },
        radiusX: r,
        radiusY: r,
    };
    rt.DrawRoundedRectangle(&box_rr, brush, sw, Some(stroke));

    let p0 = pt2(cx - 0.20 * size, cy + 0.02 * size);
    let p1 = pt2(cx - 0.04 * size, cy + 0.18 * size);
    let p2 = pt2(cx + 0.22 * size, cy - 0.14 * size);
    rt.DrawLine(p0, p1, brush, sw, Some(stroke));
    rt.DrawLine(p1, p2, brush, sw, Some(stroke));
}

/// Crisp standalone checkmark centered at (cx, cy).
pub unsafe fn draw_icon_check(
    rt: &ID2D1DCRenderTarget,
    brush: &ID2D1SolidColorBrush,
    stroke: &ID2D1StrokeStyle,
    cx: f32,
    cy: f32,
    size: f32,
    stroke_w: f32,
) {
    let p0 = pt2(cx - 0.34 * size, cy + 0.03 * size);
    let p1 = pt2(cx - 0.08 * size, cy + 0.29 * size);
    let p2 = pt2(cx + 0.36 * size, cy - 0.26 * size);
    rt.DrawLine(p0, p1, brush, stroke_w, Some(stroke));
    rt.DrawLine(p1, p2, brush, stroke_w, Some(stroke));
}

/// Crisp diagonal X close icon centered at (cx, cy).
pub unsafe fn draw_icon_close(
    rt: &ID2D1DCRenderTarget,
    brush: &ID2D1SolidColorBrush,
    stroke: &ID2D1StrokeStyle,
    cx: f32,
    cy: f32,
    radius: f32,
    stroke_w: f32,
) {
    rt.DrawLine(
        pt2(cx - radius, cy - radius),
        pt2(cx + radius, cy + radius),
        brush,
        stroke_w,
        Some(stroke),
    );
    rt.DrawLine(
        pt2(cx - radius, cy + radius),
        pt2(cx + radius, cy - radius),
        brush,
        stroke_w,
        Some(stroke),
    );
}

/// Crisp '+' icon centered at (cx, cy).
pub unsafe fn draw_icon_plus(
    rt: &ID2D1DCRenderTarget,
    brush: &ID2D1SolidColorBrush,
    stroke: &ID2D1StrokeStyle,
    cx: f32,
    cy: f32,
    radius: f32,
    stroke_w: f32,
) {
    rt.DrawLine(
        pt2(cx - radius, cy),
        pt2(cx + radius, cy),
        brush,
        stroke_w,
        Some(stroke),
    );
    rt.DrawLine(
        pt2(cx, cy - radius),
        pt2(cx, cy + radius),
        brush,
        stroke_w,
        Some(stroke),
    );
}

/// Small lined sticky-note icon centered at (cx, cy).
pub unsafe fn draw_icon_note(
    rt: &ID2D1DCRenderTarget,
    brush: &ID2D1SolidColorBrush,
    stroke: &ID2D1StrokeStyle,
    cx: f32,
    cy: f32,
    size: f32,
) {
    let half = size * 0.44;
    let sw = (size * 0.12).max(1.0);
    let rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: cx - half,
            top: cy - half,
            right: cx + half,
            bottom: cy + half,
        },
        radiusX: 0.16 * size,
        radiusY: 0.16 * size,
    };
    rt.DrawRoundedRectangle(&rr, brush, sw, Some(stroke));
    rt.DrawLine(
        pt2(cx - 0.24 * size, cy - 0.12 * size),
        pt2(cx + 0.24 * size, cy - 0.12 * size),
        brush,
        sw * 0.9,
        Some(stroke),
    );
    rt.DrawLine(
        pt2(cx - 0.24 * size, cy + 0.14 * size),
        pt2(cx + 0.12 * size, cy + 0.14 * size),
        brush,
        sw * 0.9,
        Some(stroke),
    );
}

/// Crisp pushpin icon centered at (cx, cy).
#[allow(clippy::too_many_arguments)]
pub unsafe fn draw_icon_pin(
    d2d: &ID2D1Factory,
    rt: &ID2D1DCRenderTarget,
    brush: &ID2D1SolidColorBrush,
    stroke: &ID2D1StrokeStyle,
    cx: f32,
    cy: f32,
    size: f32,
    filled: bool,
) {
    let sw = (size * 0.115).max(1.1);
    if let Ok(path) = d2d.CreatePathGeometry() {
        if let Ok(sink) = path.Open() {
            let head_w = 0.28 * size;
            let bar_w = 0.42 * size;
            let top_y = cy - 0.38 * size;
            let mid_y = cy - 0.04 * size;
            let base_y = cy + 0.12 * size;
            sink.BeginFigure(pt2(cx - head_w, top_y), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddLine(pt2(cx + head_w, top_y));
            sink.AddLine(pt2(cx + head_w * 0.85, mid_y));
            sink.AddLine(pt2(cx + bar_w, base_y));
            sink.AddLine(pt2(cx - bar_w, base_y));
            sink.AddLine(pt2(cx - head_w * 0.85, mid_y));
            sink.EndFigure(windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_END_CLOSED);
            let _ = sink.Close();
        }
        if filled {
            rt.FillGeometry(&path, brush, None);
        }
        rt.DrawGeometry(&path, brush, sw, Some(stroke));
    }
    rt.DrawLine(
        pt2(cx, cy + 0.12 * size),
        pt2(cx, cy + 0.44 * size),
        brush,
        sw,
        Some(stroke),
    );
}
