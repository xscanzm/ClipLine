use std::collections::HashMap;
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1BitmapBrush, ID2D1Factory, ID2D1Layer, ID2D1PathGeometry,
    ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_BITMAP_BRUSH_PROPERTIES, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES,
    D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
    D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_LAYER_OPTIONS_NONE,
    D2D1_LAYER_PARAMETERS, D2D1_LINE_JOIN_ROUND, D2D1_STROKE_STYLE_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

use crate::draw::{build_path, col, col_rgba, d2d_rect, d2d_rrect, draw_icon, pt2, to_d2d_matrix, DrawCtx, Icon, TextFormats};
use crate::i18n::t;
use crate::layout::{
    compute_card_layouts, compute_panel_metrics, get_clip_capsule_rects, get_clip_header_buttons,
    get_list_rect, get_memo_body_rect, get_memo_header_buttons, get_scroll_arrow_rects,
    get_shot_capsule_rects, get_shot_overlay_rects, get_top_pills_rects, rope_y_at, sag_amount,
    CardLayout, HitPart, Rect, ROPE_TOP,
};
use crate::model::{
    clip_palette, fade_alpha, memo_palette, Card, MemoLineKind, Rgba, UiTheme, FRAME_INSET,
    FRAME_RADIUS, MEMO_ROW_HEIGHT, PIN_HEIGHT, PIN_OVERLAP, PIN_WIDTH, ROW_HEIGHT,
};
use crate::state::LineState;
use crate::win::LayeredSurface;

pub struct Renderer {
    pub d2d_factory: ID2D1Factory, pub dwrite_factory: IDWriteFactory,
    pub round_cap_style: ID2D1StrokeStyle, pub formats: TextFormats, pub surface: Option<LayeredSurface>,
    thumb_cache: HashMap<String, (u64, ID2D1BitmapBrush, f32, f32)>,
    rope_cache: Option<(i32, i32, ID2D1PathGeometry)>,
}

impl Renderer {
    pub fn new() -> windows::core::Result<Self> {
        unsafe {
            let d2d_factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite_factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let round_cap_style = d2d_factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, ..Default::default() },
                None,
            )?;
            let formats = TextFormats::new(&dwrite_factory)?;
            Ok(Self { d2d_factory, dwrite_factory, round_cap_style, formats, surface: None, thumb_cache: HashMap::new(), rope_cache: None })
        }
    }
    pub fn release_surface(&mut self) { self.thumb_cache.clear(); self.surface = None; }
    pub fn has_surface(&self) -> bool { self.surface.is_some() }
    pub fn ensure_surface(&mut self, w: i32, h: i32, dpi: f32) -> windows::core::Result<()> {
        if LayeredSurface::ensure(&mut self.surface, &self.d2d_factory, w, h, dpi)? { self.thumb_cache.clear(); }
        Ok(())
    }
    pub fn present_layered(&self, hwnd: HWND, x: i32, y: i32) { if let Some(s) = &self.surface { s.present(hwnd, x, y); } }
    pub fn move_layered(&self, hwnd: HWND, x: i32, y: i32) { LayeredSurface::move_window(hwnd, x, y); }

    #[allow(clippy::too_many_arguments)]
    pub fn render(&mut self, state: &LineState, scroll_x: f32, dark: bool, is_zh: bool, hovered_id: Option<&str>, hovered_part: Option<HitPart>, now: f64) -> windows::core::Result<(f32, f32)> {
        let Some(surf) = self.surface.as_ref() else { return Ok((360.0, 312.0)) };
        let width_dip = surf.width_px as f32 / (surf.dpi / 96.0);
        let cards = state.visible_cards();
        let layouts = compute_card_layouts(&cards, width_dip, scroll_x, state.rope_impulse);
        let sel_orders = state.selected_screenshot_order_map();
        let sel_count = sel_orders.len();
        let (panel_h, shot_capsule_y) = compute_panel_metrics(&cards, &layouts, sel_count > 0);
        let theme = UiTheme::for_dark(dark);

        let active_ids: std::collections::HashSet<&str> = cards.iter().map(|c| c.id.as_str()).collect();
        self.thumb_cache.retain(|k, _| active_ids.contains(k.as_str()));

        unsafe {
            let props = D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0 };
            let bp = D2D1_BITMAP_BRUSH_PROPERTIES { extendModeX: D2D1_EXTEND_MODE_CLAMP, extendModeY: D2D1_EXTEND_MODE_CLAMP, interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR };
            for card in &cards {
                if let Some((shot, thumb)) = card.as_shot().and_then(|s| s.thumb.as_ref().map(|t| (s, t))) {
                    if self.thumb_cache.get(&card.id).is_none_or(|(g, ..)| *g != shot.thumb_gen) {
                        if let Ok(bmp) = surf.rt.CreateBitmap(D2D_SIZE_U { width: thumb.width, height: thumb.height }, Some(thumb.bgra.as_ptr() as *const _), thumb.width * 4, &props) {
                            if let Ok(brush) = surf.rt.CreateBitmapBrush(&bmp, Some(&bp), None) {
                                self.thumb_cache.insert(card.id.clone(), (shot.thumb_gen, brush, thumb.width as f32, thumb.height as f32));
                            }
                        }
                    }
                }
            }

            let rope_key = (width_dip.round() as i32, (state.rope_impulse * 10.0).round() as i32);
            if self.rope_cache.as_ref().is_none_or(|(w, i, _)| (*w, *i) != rope_key) {
                let sag = sag_amount(width_dip) + state.rope_impulse;
                let (p0, q, p2) = (pt2(-20.0, ROPE_TOP), pt2(width_dip * 0.5, ROPE_TOP + 2.0 * sag), pt2(width_dip + 20.0, ROPE_TOP));
                let (c1, c2) = (pt2(p0.x + (2.0 / 3.0) * (q.x - p0.x), p0.y + (2.0 / 3.0) * (q.y - p0.y)), pt2(p2.x + (2.0 / 3.0) * (q.x - p2.x), p2.y + (2.0 / 3.0) * (q.y - p2.y)));
                if let Some(path) = build_path(&self.d2d_factory, |sink| {
                    sink.BeginFigure(p0, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: c1, point2: c2, point3: p2 });
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                }) { self.rope_cache = Some((rope_key.0, rope_key.1, path)); }
            }

            let ctx = DrawCtx { d2d: &self.d2d_factory, dwrite: &self.dwrite_factory, rt: &surf.rt, solid: &surf.solid, round_cap: &self.round_cap_style, formats: &self.formats, theme };
            ctx.rt.BeginDraw();
            ctx.rt.SetTransform(&Matrix3x2::identity());
            ctx.rt.Clear(Some(&D2D1_COLOR_F::default()));

            if let Some((_, _, rope)) = &self.rope_cache {
                for (dy, color, w) in [(1.2, theme.rope_shadow, 1.6), (0.0, theme.rope_main, 1.25), (-0.35, theme.rope_spec, 0.5)] {
                    ctx.rt.SetTransform(&Matrix3x2::translation(0.0, dy));
                    ctx.solid.SetColor(&col_rgba(color));
                    ctx.rt.DrawGeometry(rope, ctx.solid, w, None);
                }
                ctx.rt.SetTransform(&Matrix3x2::identity());
            }

            paint_top_pills(&ctx, state, width_dip, hovered_part, is_zh);
            if cards.is_empty() {
                paint_empty_hint(&ctx, width_dip, state, is_zh);
            } else {
                for (card, lay) in cards.iter().zip(layouts.iter()).filter(|(_, l)| l.card_rect.right >= -300.0 && l.card_rect.left <= width_dip + 300.0) {
                    paint_card(&ctx, &surf.layer, &self.thumb_cache, state, card, lay, sel_orders.get(&card.id).copied(), sel_count > 0, hovered_id, hovered_part, is_zh, now);
                }
                let (arrow_l, arrow_r) = get_scroll_arrow_rects(&cards, width_dip, scroll_x, panel_h);
                for (rect, icon, part) in [(arrow_l, Icon::ChevronLeft, HitPart::ScrollLeft), (arrow_r, Icon::ChevronRight, HitPart::ScrollRight)] {
                    if rect.is_valid() {
                        let hov = hovered_part == Some(part);
                        ctx.draw_capsule_shell(rect, hov, 0.96);
                        draw_icon(&ctx, icon, rect.center_x(), rect.center_y(), 12.0, if hov { theme.capsule_accent } else { theme.capsule_text });
                    }
                }
                if sel_count > 0 { paint_shot_capsule(&ctx, sel_count, width_dip, shot_capsule_y, hovered_part, is_zh); }
            }

            ctx.rt.SetTransform(&Matrix3x2::identity());
            ctx.rt.EndDraw(None, None)?;
        }
        Ok((panel_h, shot_capsule_y))
    }
}

unsafe fn draw_circle_btn(ctx: &DrawCtx<'_>, r: Rect, bg: Rgba, border: Rgba, icon: Icon, icon_sz: f32, fg: Rgba) {
    ctx.fill_ellipse(r.center_x(), r.center_y(), r.width() * 0.5, r.height() * 0.5, bg);
    ctx.stroke_ellipse(r.center_x(), r.center_y(), r.width() * 0.5, r.height() * 0.5, border, 0.8);
    draw_icon(ctx, icon, r.center_x(), r.center_y(), icon_sz, fg);
}

unsafe fn draw_capsule_close(ctx: &DrawCtx<'_>, r: Rect, hov: bool, icon_sz: f32) {
    if hov { ctx.fill_ellipse(r.center_x(), r.center_y(), r.width() * 0.5, r.height() * 0.5, Rgba::new(220, 60, 60, 35)); }
    draw_icon(ctx, Icon::Close, r.center_x(), r.center_y(), icon_sz, if hov { Rgba::rgb(210, 50, 50) } else { ctx.theme.capsule_subtext });
}

unsafe fn paint_top_pills(ctx: &DrawCtx<'_>, state: &LineState, width: f32, hovered_part: Option<HitPart>, is_zh: bool) {
    let (memo_r, search_r) = get_top_pills_rects(width, state.rope_impulse, state.is_filtering());
    let memo_hov = hovered_part == Some(HitPart::NewMemoBtn);
    ctx.draw_capsule_shell(memo_r, memo_hov, 1.0);
    if memo_hov { ctx.fill_rrect(memo_r.adjusted(1.5, 1.5, -1.5, -1.5), (memo_r.height() - 3.0) * 0.5, ctx.theme.capsule_accent_bg); }
    ctx.draw_icon_text(memo_r, &ctx.formats.capsule, (Icon::Plus, 9.0, 5.0, t(is_zh, "便签", "Note")), if memo_hov { ctx.theme.capsule_accent } else { ctx.theme.capsule_text });

    let active = hovered_part == Some(HitPart::SearchBtn) || state.is_filtering();
    ctx.draw_capsule_shell(search_r, active, 1.0);
    let sc = if active { ctx.theme.capsule_accent } else { ctx.theme.capsule_text };
    if state.is_filtering() {
        let lbl = if !state.search_query.trim().is_empty() { state.search_query.trim() } else { t(is_zh, "筛选中", "Filtered") };
        ctx.draw_icon_text(search_r, &ctx.formats.btn, (Icon::Search, 10.0, 4.0, lbl), sc);
    } else { draw_icon(ctx, Icon::Search, search_r.center_x(), search_r.center_y(), 11.5, sc); }
}

unsafe fn paint_empty_hint(ctx: &DrawCtx<'_>, width: f32, state: &LineState, is_zh: bool) {
    let text = if state.is_filtering() { t(is_zh, "未找到匹配卡片 · 点击左上角放大镜清除筛选", "No matches · Click search pill to clear") } else { t(is_zh, "截图、复制文字，或点左上角「+ 便签」开始记录", "Take a shot, copy text, or click + Note") };
    let (Some(_), tw, th) = ctx.measure_text(text, &ctx.formats.hint, 800.0, 40.0) else { return };
    let (bw, bh) = (tw + 36.0, th + 14.0);
    let rect = Rect::from_xywh((width - bw) * 0.5, rope_y_at(width * 0.5, width, state.rope_impulse) + 36.0, bw, bh);
    ctx.fill_rrect(rect, bh * 0.5, ctx.theme.hint_bg); ctx.stroke_rrect(rect, bh * 0.5, ctx.theme.hint_border, 0.85);
    ctx.draw_text(text, &ctx.formats.hint, rect, ctx.theme.hint_text, true);
}

#[allow(clippy::too_many_arguments)]
unsafe fn paint_card(
    ctx: &DrawCtx<'_>, layer: &ID2D1Layer, thumb_cache: &HashMap<String, (u64, ID2D1BitmapBrush, f32, f32)>,
    state: &LineState, item: &Card, lay: &CardLayout, sel_order: Option<usize>, has_any_sel_shot: bool,
    hovered_id: Option<&str>, hovered_part: Option<HitPart>, is_zh: bool, now: f64,
) {
    ctx.rt.SetTransform(&to_d2d_matrix(lay.transform));
    if item.anim.falling {
        let p = item.anim.fall_progress;
        let lp = D2D1_LAYER_PARAMETERS {
            contentBounds: d2d_rect(lay.card_rect.adjusted(-80.0, -80.0, 80.0, 80.0)),
            geometricMask: std::mem::ManuallyDrop::new(None), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(), opacity: (1.0 - p * p * p).max(0.0),
            opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS_NONE,
        };
        ctx.rt.PushLayer(&lp, layer);
    }

    let cr = lay.card_rect;
    let card_rad = if item.is_shot() { FRAME_RADIUS.min(cr.width() * 0.25).min(cr.height() * 0.25).max(6.0) } else { 12.0 };
    ctx.draw_card_shadow(cr, card_rad, item.anim.hover_t);
    if item.is_memo() { paint_memo_card(ctx, item, cr, hovered_id, hovered_part, is_zh); }
    else if item.is_clip() { paint_clip_card(ctx, state, item, cr, hovered_id, hovered_part, is_zh, now); }
    else { paint_shot_card(ctx, thumb_cache, item, cr, sel_order.is_some()); }

    // Aluminum Clothespin
    let pin_r = Rect::from_xywh(lay.anchor.x - PIN_WIDTH * 0.5, cr.top - PIN_HEIGHT + PIN_OVERLAP, PIN_WIDTH, PIN_HEIGHT);
    ctx.fill_rrect(pin_r.adjusted(0.0, 1.5, 0.0, 1.5), 3.5, Rgba::new(0, 0, 0, 65));
    if let Some(grad) = ctx.linear_brush(pt2(pin_r.left, pin_r.top), pt2(pin_r.right, pin_r.top), &[
        (0.0, col(178, 182, 190, 255)), (0.35, col(242, 245, 250, 255)), (0.65, col(210, 215, 224, 255)), (1.0, col(158, 162, 172, 255)),
    ]) { ctx.rt.FillRoundedRectangle(&d2d_rrect(pin_r, 3.5), &grad); }
    if let Some(st) = ctx.linear_brush(pt2(pin_r.left, pin_r.top), pt2(pin_r.left, pin_r.bottom), &[(0.0, col(255, 255, 255, 220)), (1.0, col(0, 0, 0, 50))]) {
        ctx.rt.DrawRoundedRectangle(&d2d_rrect(pin_r, 3.5), &st, 0.6, None);
    }
    ctx.fill_rrect(Rect::from_xywh(lay.anchor.x - 2.5, pin_r.top + 8.5, 5.0, 1.4), 0.7, Rgba::new(0, 0, 0, 85));

    let same_card = hovered_id == Some(item.id.as_str());
    if item.anim.hovered && !item.anim.falling {
        let x_hov = same_card && hovered_part == Some(HitPart::Cross);
        draw_circle_btn(ctx, lay.cross_rect, if x_hov { Rgba::new(230, 65, 65, 235) } else { ctx.theme.capsule_bg }, ctx.theme.capsule_border, Icon::Close, 8.5, if x_hov { Rgba::rgb(255, 255, 255) } else { ctx.theme.capsule_text });
    }

    if let Some(shot) = item.as_shot().filter(|_| !item.anim.falling) {
        let (chk_r, ql_r, star_r, pin_r) = get_shot_overlay_rects(cr);
        if item.anim.hovered || sel_order.is_some() || has_any_sel_shot {
            let (rad, fill, bd) = if sel_order.is_some() { (chk_r.width() * 0.5, Rgba::rgb(59, 130, 246), Rgba::rgb(255, 255, 255)) } else { (chk_r.width() * 0.5, Rgba::new(255, 255, 255, 220), Rgba::new(120, 130, 145, 180)) };
            ctx.fill_ellipse(chk_r.center_x(), chk_r.center_y(), rad, rad, fill);
            ctx.stroke_ellipse(chk_r.center_x(), chk_r.center_y(), rad, rad, bd, 1.15);
            if let Some(ord) = sel_order { ctx.draw_text(&ord.to_string(), &ctx.formats.row_cop, chk_r, Rgba::rgb(255, 255, 255), false); }
        }
        if item.anim.hovered {
            let ql_hov = same_card && hovered_part == Some(HitPart::ShotQuickLook);
            draw_circle_btn(ctx, ql_r, ctx.theme.capsule_bg, ctx.theme.capsule_border, Icon::Eye, 10.0, if ql_hov { ctx.theme.capsule_accent } else { ctx.theme.capsule_text });
        }
        if item.anim.hovered || shot.starred {
            let star_hov = same_card && hovered_part == Some(HitPart::ShotStar);
            let fg = if shot.starred { Rgba::rgb(255, 255, 255) } else if star_hov { Rgba::rgb(245, 158, 11) } else { ctx.theme.capsule_text };
            draw_circle_btn(ctx, star_r, if shot.starred { Rgba::rgb(245, 158, 11) } else { ctx.theme.capsule_bg }, ctx.theme.capsule_border, Icon::Star(shot.starred), 9.5, fg);
        }
        if item.anim.hovered || shot.pinned_desktop {
            let pin_hov = same_card && hovered_part == Some(HitPart::ShotPin);
            let fg = if shot.pinned_desktop { Rgba::rgb(255, 255, 255) } else if pin_hov { ctx.theme.capsule_accent } else { ctx.theme.capsule_text };
            draw_circle_btn(ctx, pin_r, if shot.pinned_desktop { Rgba::rgb(22, 163, 74) } else { ctx.theme.capsule_bg }, ctx.theme.capsule_border, Icon::Pin(shot.pinned_desktop), 9.5, fg);
        }
    }

    if let Some(clip) = item.as_clip().filter(|c| !c.selected_ids.is_empty()) {
        let (tot, cp, cl) = get_clip_capsule_rects(item, cr);
        if tot.is_valid() {
            ctx.draw_capsule_shell(tot, false, 1.0);
            let cp_hov = same_card && hovered_part == Some(HitPart::ClipCapsuleCopy);
            if cp_hov { ctx.fill_rrect(cp.adjusted(2.0, 2.0, -2.0, -2.0), (tot.height() - 4.0) * 0.5, ctx.theme.capsule_accent_bg); }
            let lbl = if is_zh { format!("复制所选 ({})", clip.selected_ids.len()) } else { format!("Copy ({})", clip.selected_ids.len()) };
            ctx.draw_icon_text(cp, &ctx.formats.capsule, (Icon::Copy, 11.0, 5.0, &lbl), if cp_hov { ctx.theme.capsule_accent } else { ctx.theme.capsule_text });
            ctx.solid.SetColor(&col_rgba(ctx.theme.capsule_border));
            ctx.rt.DrawLine(pt2(cp.right + 2.0, tot.top + 5.5), pt2(cp.right + 2.0, tot.bottom - 5.5), ctx.solid, 0.85, None);
            draw_capsule_close(ctx, cl.adjusted(2.0, 2.0, -2.0, -2.0), same_card && hovered_part == Some(HitPart::ClipCapsuleClose), 7.5);
        }
    } else {
        let a = fade_alpha(item.anim.copied_time, now).max(item.as_clip().map_or(0.0, |c| fade_alpha(c.copied_row_time, now)));
        if a > 0.01 {
            let txt = t(is_zh, "已复制", "Copied");
            let (_, tw, _) = ctx.measure_text(txt, &ctx.formats.badge, 240.0, 30.0);
            let badge = Rect::from_xywh(cr.center_x() - (tw + 36.5) * 0.5, cr.bottom + 8.0, tw + 36.5, 26.0);
            ctx.draw_capsule_shell(badge, false, a);
            ctx.draw_icon_text(badge, &ctx.formats.badge, (Icon::Check, 10.0, 4.5, txt), ctx.theme.copied_fg.with_alpha((255.0 * a) as u8));
        }
    }

    if item.anim.falling { ctx.rt.PopLayer(); }
    ctx.rt.SetTransform(&Matrix3x2::identity());
}

unsafe fn paint_shot_capsule(ctx: &DrawCtx<'_>, count: usize, width: f32, y: f32, hovered_part: Option<HitPart>, is_zh: bool) {
    let (tot, cp, sv, sh, cl) = get_shot_capsule_rects(count, width, y);
    if !tot.is_valid() { return; }
    ctx.draw_capsule_shell(tot, false, 1.0);
    let cp_lbl = if is_zh { format!("批量复制 ({count})") } else { format!("Copy ({count})") };
    for (rect, part, icon, lbl) in [(cp, HitPart::ShotCapsuleCopy, Icon::Copy, cp_lbl.as_str()), (sv, HitPart::ShotCapsuleStitchV, Icon::StitchV, t(is_zh, "竖拼", "Vert")), (sh, HitPart::ShotCapsuleStitchH, Icon::StitchH, t(is_zh, "横拼", "Horiz"))] {
        let hov = hovered_part == Some(part);
        if hov { ctx.fill_rrect(rect.adjusted(2.0, 2.0, -2.0, -2.0), (tot.height() - 4.0) * 0.5, ctx.theme.capsule_accent_bg); }
        ctx.draw_icon_text(rect, &ctx.formats.capsule, (icon, 11.0, 4.5, lbl), if hov { ctx.theme.capsule_accent } else { ctx.theme.capsule_text });
    }
    ctx.solid.SetColor(&col_rgba(ctx.theme.capsule_border));
    for sx in [cp.right + 2.5, sv.right + 2.5, sh.right + 2.5] { ctx.rt.DrawLine(pt2(sx, tot.top + 6.5), pt2(sx, tot.bottom - 6.5), ctx.solid, 0.85, None); }
    draw_capsule_close(ctx, cl.adjusted(3.0, 3.0, -3.0, -3.0), hovered_part == Some(HitPart::ShotCapsuleClose), 8.5);
}

unsafe fn paint_shot_card(ctx: &DrawCtx<'_>, thumb_cache: &HashMap<String, (u64, ID2D1BitmapBrush, f32, f32)>, item: &Card, cr: Rect, selected: bool) {
    let Some(shot) = item.as_shot() else { return };
    let rad = FRAME_RADIUS.min(cr.width() * 0.25).min(cr.height() * 0.25).max(6.0);
    if let Some(glass) = ctx.linear_brush(pt2(cr.left, cr.top), pt2(cr.left, cr.bottom), &[(0.0, col_rgba(ctx.theme.frame_top)), (1.0, col_rgba(ctx.theme.frame_bot))]) {
        ctx.rt.FillRoundedRectangle(&d2d_rrect(cr, rad), &glass);
    }
    if selected {
        ctx.stroke_rrect(cr, rad, Rgba::rgb(59, 130, 246), 2.2);
    } else {
        if let Some(bd) = ctx.linear_brush(pt2(cr.left, cr.top), pt2(cr.left, cr.bottom), &[(0.0, col_rgba(ctx.theme.frame_border_top)), (0.5, col_rgba(ctx.theme.frame_border_mid)), (1.0, col_rgba(ctx.theme.frame_border_bot))]) {
            ctx.rt.DrawRoundedRectangle(&d2d_rrect(cr, rad), &bd, 1.0, None);
        }
        ctx.stroke_rrect(cr, rad, if shot.starred { Rgba::new(245, 158, 11, 185) } else { Rgba::new(0, 0, 0, 20) }, if shot.starred { 1.5 } else { 0.5 });
    }
    let pr = cr.adjusted(FRAME_INSET, FRAME_INSET, -FRAME_INSET, -FRAME_INSET);
    let inner_rad = (rad - FRAME_INSET).max(2.0);
    if shot.photo_w < pr.width() - 0.5 || shot.photo_h < pr.height() - 0.5 {
        ctx.fill_rrect(pr, inner_rad, if ctx.theme.dark { Rgba::new(22, 27, 36, 220) } else { Rgba::new(238, 242, 247, 235) });
    }
    let img_r = Rect::from_xywh(pr.left + (pr.width() - shot.photo_w) * 0.5, pr.top + (pr.height() - shot.photo_h) * 0.5, shot.photo_w, shot.photo_h);
    let img_rad = inner_rad.min(img_r.width() * 0.25).min(img_r.height() * 0.25).max(3.0);
    if let Some((_, brush, bw, bh)) = thumb_cache.get(&item.id) {
        brush.SetTransform(&Matrix3x2 { M11: if *bw > 0.0 { shot.photo_w / *bw } else { 1.0 }, M12: 0.0, M21: 0.0, M22: if *bh > 0.0 { shot.photo_h / *bh } else { 1.0 }, M31: img_r.left, M32: img_r.top });
        ctx.rt.FillRoundedRectangle(&d2d_rrect(img_r, img_rad), brush);
    } else { ctx.fill_rrect(img_r, img_rad, Rgba::rgb(230, 235, 242)); }
    ctx.stroke_rrect(pr, inner_rad, Rgba::new(255, 255, 255, 50), 0.6);
}

#[allow(clippy::too_many_arguments)]
unsafe fn paint_clip_card(ctx: &DrawCtx<'_>, state: &LineState, item: &Card, cr: Rect, hovered_id: Option<&str>, hovered_part: Option<HitPart>, is_zh: bool, now: f64) {
    let Some(clip) = item.as_clip() else { return };
    let p = clip_palette(clip.page_index, ctx.theme.dark);
    ctx.draw_paper_shell(cr, p);
    ctx.draw_text(t(is_zh, "剪贴文本", "Clipboard"), &ctx.formats.card_header, Rect::from_xywh(cr.left + 8.0, cr.top + 3.0, 86.0, 18.0), p.subtext, false);

    let (b1, b2) = get_clip_header_buttons(item, cr);
    let same = hovered_id == Some(item.id.as_str());
    if b1.is_valid() {
        let hov = same && matches!(hovered_part, Some(HitPart::ClipBtnSelect | HitPart::ClipBtnAll));
        ctx.fill_rrect(b1, 3.5, Rgba::new(0, 0, 0, if hov { 24 } else { 10 }));
        ctx.stroke_rrect(b1, 3.5, p.border, 0.7);
        if !clip.multi_select { ctx.draw_icon_text(b1, &ctx.formats.btn_lead, (Icon::CheckSquare, 8.5, 3.5, t(is_zh, "多选", "Select")), p.text); }
        else { ctx.draw_text(t(is_zh, "全选", "All"), &ctx.formats.btn, b1, p.text, false); }
    }
    if b2.is_valid() {
        let hov = same && hovered_part == Some(HitPart::ClipBtnExit);
        ctx.fill_rrect(b2, 3.5, Rgba::new(220, 50, 50, if hov { 30 } else { 12 }));
        ctx.stroke_rrect(b2, 3.5, Rgba::new(220, 50, 50, if hov { 160 } else { 80 }), 0.7);
        ctx.draw_text(t(is_zh, "退出", "Exit"), &ctx.formats.btn, b2, if hov { Rgba::rgb(200, 40, 40) } else { p.text }, false);
    }
    ctx.solid.SetColor(&col_rgba(p.border));
    ctx.rt.DrawLine(pt2(cr.left + 6.0, cr.top + 23.0), pt2(cr.right - 6.0, cr.top + 23.0), ctx.solid, 0.6, None);

    let (lr, snips, cop_active) = (get_list_rect(cr), state.page_snippets(clip.page_index), fade_alpha(clip.copied_row_time, now) > 0.0);
    ctx.rt.PushAxisAlignedClip(&d2d_rect(lr), D2D1_ANTIALIAS_MODE_ALIASED);
    for (idx, snip) in snips.iter().enumerate() {
        let ry = lr.top + idx as f32 * ROW_HEIGHT - clip.scroll_y;
        if ry + ROW_HEIGHT < lr.top - 2.0 || ry > lr.bottom + 2.0 { continue; }
        let rr = Rect::from_xywh(lr.left, ry, lr.width(), ROW_HEIGHT);
        let (is_sel, is_hov, is_cop) = (clip.selected_ids.contains(&snip.id), item.anim.hovered && clip.hovered_row == Some(idx), cop_active && clip.copied_row == Some(idx));
        let row_bg = rr.adjusted(1.0, 1.0, -1.0, -1.0);
        if is_cop { ctx.fill_rrect(row_bg, 3.0, Rgba::new(76, 175, 80, 50)); ctx.stroke_rrect(row_bg, 3.0, Rgba::new(76, 175, 80, 180), 0.8); }
        else if is_sel { ctx.fill_rrect(row_bg, 3.0, Rgba::new(59, 130, 246, 45)); ctx.stroke_rrect(row_bg, 3.0, Rgba::new(59, 130, 246, 180), 0.9); }
        else if is_hov { ctx.fill_rrect(row_bg, 3.0, p.highlight); }

        let chk = Rect::from_xywh(rr.left + 3.0, ry + 4.5, 13.0, 13.0);
        if is_sel { ctx.fill_rrect(chk, 2.5, Rgba::rgb(59, 130, 246)); draw_icon(ctx, Icon::Check, chk.center_x(), chk.center_y(), 8.5, Rgba::rgb(255, 255, 255)); }
        else if clip.multi_select { ctx.stroke_rrect(chk, 2.5, p.subtext, 1.0); }
        else { ctx.draw_text(&format!("{}.", idx + 1 + clip.page_index * 10), if is_cop { &ctx.formats.row_bold } else { &ctx.formats.row }, Rect::from_xywh(rr.left + 2.0, ry, 18.0, ROW_HEIGHT), if is_cop { ctx.theme.copied_fg } else { p.subtext }, false); }

        let mut tx = rr.left + 20.0;
        if let Some(c) = snip.color {
            let sw_r = Rect::from_xywh(tx, ry + 6.0, 10.0, 10.0);
            ctx.fill_rrect(sw_r, 2.5, c);
            ctx.stroke_rrect(sw_r, 2.5, Rgba::new(0, 0, 0, 50), 0.6);
            tx += 13.5;
        }
        let r_res = if is_cop { 50.0 } else if is_hov { 54.0 } else if snip.pinned { 44.0 } else { 34.0 };
        ctx.draw_text(&snip.preview, &ctx.formats.row, Rect::from_xywh(tx, ry, (rr.right - tx - r_res).max(24.0), ROW_HEIGHT), if is_cop { ctx.theme.copied_fg } else if snip.is_url { ctx.theme.url_text } else { p.text }, true);
        if is_cop {
            let cop_r = Rect::from_xywh(rr.right - 46.0, ry + 3.0, 44.0, ROW_HEIGHT - 6.0);
            ctx.fill_rrect(cop_r, 3.0, ctx.theme.copied_bg);
            ctx.stroke_rrect(cop_r, 3.0, ctx.theme.copied_fg.with_alpha(180), 0.8);
            ctx.draw_text(t(is_zh, "已复制", "Copied"), &ctx.formats.row_cop, cop_r, ctx.theme.copied_fg, false);
        } else if is_hov {
            let (del_r, pin_r) = (Rect::from_xywh(rr.right - 18.0, ry + 3.0, 16.0, 16.0), Rect::from_xywh(rr.right - 36.0, ry + 3.0, 16.0, 16.0));
            let is_del = clip.hovered_del_row == Some(idx);
            if is_del { ctx.fill_ellipse(del_r.center_x(), del_r.center_y(), 7.5, 7.5, Rgba::new(235, 75, 75, 215)); }
            draw_icon(ctx, Icon::Close, del_r.center_x(), del_r.center_y(), 7.0, if is_del { Rgba::rgb(255, 255, 255) } else { p.subtext });
            draw_icon(ctx, Icon::Star(snip.pinned), pin_r.center_x(), pin_r.center_y(), 9.5, if snip.pinned || clip.hovered_pin_row == Some(idx) { Rgba::rgb(245, 158, 11) } else { p.subtext });
            ctx.draw_text(&snip.time_ago_str(now, is_zh), &ctx.formats.time, Rect::from_xywh(rr.right - 64.0, ry, 26.0, ROW_HEIGHT), p.subtext, false);
        } else {
            if snip.pinned { draw_icon(ctx, Icon::Star(true), rr.right - 38.0, ry + ROW_HEIGHT * 0.5, 8.5, Rgba::rgb(245, 158, 11)); }
            ctx.draw_text(&snip.time_ago_str(now, is_zh), &ctx.formats.time, Rect::from_xywh(rr.right - 34.0, ry, 30.0, ROW_HEIGHT), p.subtext, false);
        }
    }
    ctx.rt.PopAxisAlignedClip();

    let max_s = clip.max_scroll_y(snips.len(), cr.height());
    if max_s > 0.0 {
        let tr_h = lr.height() - 8.0;
        let th_h = (tr_h * (lr.height() / (snips.len() as f32 * ROW_HEIGHT))).max(16.0);
        let th_y = lr.top + 4.0 + (clip.scroll_y / max_s).clamp(0.0, 1.0) * (tr_h - th_h);
        ctx.fill_rrect(Rect::from_xywh(cr.right - 5.0, th_y, 2.5, th_h), 1.25, Rgba::new(0, 0, 0, if item.anim.hovered { 45 } else { 25 }));
    }
}

unsafe fn paint_memo_card(ctx: &DrawCtx<'_>, item: &Card, cr: Rect, hovered_id: Option<&str>, hovered_part: Option<HitPart>, is_zh: bool) {
    let Some(memo) = item.as_memo() else { return };
    let p = memo_palette(memo.color_idx, ctx.theme.dark);
    ctx.draw_paper_shell(cr, p);
    let same = hovered_id == Some(item.id.as_str());
    let (pin_r, copy_r, _) = get_memo_header_buttons(cr);
    draw_icon(ctx, if memo.pinned_desktop { Icon::Pin(true) } else { Icon::Note }, cr.left + 13.0, cr.top + 11.5, 9.5, p.accent);

    let (done, total) = memo.todo_progress;
    let base_lbl = if memo.pinned_desktop { t(is_zh, "已贴桌面", "Pinned") } else { t(is_zh, "便签", "Note") };
    let hdr_lbl = if total > 0 { format!("{base_lbl} · {done}/{total}") } else { base_lbl.to_string() };
    ctx.draw_text(&hdr_lbl, &ctx.formats.card_header, Rect::from_xywh(cr.left + 21.0, cr.top + 3.0, (pin_r.left - (cr.left + 23.0)).max(36.0), 18.0), if memo.pinned_desktop || (total > 0 && done == total) { p.accent } else { p.subtext }, false);

    let draw_hdr_btn = |r: Rect, icon: Icon, bg: Option<Rgba>, fg: Rgba| {
        if let Some(c) = bg { ctx.fill_rrect(r, 4.0, c); }
        draw_icon(ctx, icon, r.center_x(), r.center_y(), 9.5, fg);
    };
    if item.anim.hovered || memo.pinned_desktop {
        let hov = same && hovered_part == Some(HitPart::MemoBtnPin);
        draw_hdr_btn(pin_r, Icon::Pin(memo.pinned_desktop), hov.then_some(p.highlight).or_else(|| memo.pinned_desktop.then_some(p.accent.with_alpha(30))), if memo.pinned_desktop || hov { p.accent } else { p.subtext });
    }
    if item.anim.hovered {
        let hov = same && hovered_part == Some(HitPart::MemoBtnCopy);
        draw_hdr_btn(copy_r, Icon::Copy, hov.then_some(p.highlight), if hov { p.text } else { p.subtext });
    }
    ctx.solid.SetColor(&col_rgba(p.border));
    ctx.rt.DrawLine(pt2(cr.left + 6.0, cr.top + 23.0), pt2(cr.right - 6.0, cr.top + 23.0), ctx.solid, 0.6, None);

    let body = get_memo_body_rect(cr);
    if !memo.lines.iter().any(|l| !l.text.is_empty() || matches!(l.kind, MemoLineKind::Todo { .. })) {
        ctx.draw_text(t(is_zh, "点击输入内容...", "Click to write..."), &ctx.formats.memo_body, Rect::from_xywh(body.left, body.top, body.width(), MEMO_ROW_HEIGHT), p.subtext, false);
        return;
    }
    let max_rows = (body.height() / MEMO_ROW_HEIGHT).floor().max(1.0) as usize;
    ctx.rt.PushAxisAlignedClip(&d2d_rect(body.adjusted(-2.0, 0.0, 2.0, 0.0)), D2D1_ANTIALIAS_MODE_ALIASED);
    for (vi, line) in memo.lines.iter().take(max_rows).enumerate() {
        let ry = body.top + vi as f32 * MEMO_ROW_HEIGHT;
        match line.kind {
            MemoLineKind::Todo { checked } => {
                let box_r = Rect::from_xywh(body.left + 1.0, ry + (MEMO_ROW_HEIGHT - 10.5) * 0.5, 10.5, 10.5);
                let chk_hov = same && memo.hovered_check_line == Some(line.line_idx);
                if checked { ctx.fill_rrect(box_r, 2.5, Rgba::new(46, 155, 82, 240)); draw_icon(ctx, Icon::Check, box_r.center_x(), box_r.center_y(), 7.0, Rgba::rgb(255, 255, 255)); }
                else { if chk_hov { ctx.fill_rrect(box_r, 2.5, p.accent.with_alpha(30)); } ctx.stroke_rrect(box_r, 2.5, if chk_hov { p.accent } else { p.subtext }, 1.1); }
                let (tx, tw) = (box_r.right + 5.5, (body.right - box_r.right - 5.5).max(20.0));
                if let (Some(tl), mw, _) = ctx.measure_text(&line.text, &ctx.formats.memo_body, tw, MEMO_ROW_HEIGHT) {
                    ctx.solid.SetColor(&col_rgba(if checked { p.subtext } else { p.text }));
                    ctx.rt.DrawTextLayout(pt2(tx, ry), &tl, ctx.solid, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_CLIP);
                    if checked && !line.text.is_empty() { let mid = ry + MEMO_ROW_HEIGHT * 0.5 + 0.5; ctx.rt.DrawLine(pt2(tx, mid), pt2(tx + mw.min(tw), mid), ctx.solid, 0.9, None); }
                }
            }
            MemoLineKind::Plain if !line.text.is_empty() => {
                ctx.draw_text(&line.text, if vi == 0 { &ctx.formats.memo_title } else { &ctx.formats.memo_body }, Rect::from_xywh(body.left, ry, body.width(), MEMO_ROW_HEIGHT), p.text, true);
            }
            _ => {}
        }
    }
    ctx.rt.PopAxisAlignedClip();
    if memo.lines.len() > max_rows { ctx.draw_text(&format!("+{}...", memo.lines.len() - max_rows), &ctx.formats.btn_lead, Rect::from_xywh(body.left, cr.bottom - 14.0, 48.0, 12.0), p.subtext, false); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::imaging::encode_bgra_buffer_to_png;
    use crate::model::{now_unix_secs, ThumbBitmap};
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, GetWindowRect, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP};

    fn make_sample_thumb(r: u8, g: u8, b: u8) -> ThumbBitmap {
        let (w, h) = (272u32, 184u32);
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            let grad = (y as f32 / h as f32 * 50.0) as u8;
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                bgra[i..i + 4].copy_from_slice(&[b.saturating_add(grad), g.saturating_add(grad / 2), r, 255]);
            }
        }
        ThumbBitmap { width: w, height: h, bgra }
    }

    fn composite_to_png(pbgra: &[u8], w: u32, h: u32, bg: (f32, f32, f32)) -> Vec<u8> {
        let mut out = vec![0u8; pbgra.len()];
        for (src, dst) in pbgra.chunks_exact(4).zip(out.chunks_exact_mut(4)) {
            let a = src[3] as f32 / 255.0;
            dst[0] = ((src[0] as f32 / 255.0 + bg.2 * (1.0 - a)) * 255.0).clamp(0.0, 255.0) as u8;
            dst[1] = ((src[1] as f32 / 255.0 + bg.1 * (1.0 - a)) * 255.0).clamp(0.0, 255.0) as u8;
            dst[2] = ((src[2] as f32 / 255.0 + bg.0 * (1.0 - a)) * 255.0).clamp(0.0, 255.0) as u8;
            dst[3] = 255;
        }
        encode_bgra_buffer_to_png(w, h, &out).unwrap()
    }

    #[test]
    #[ignore]
    fn visual_smoke_render() {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let mut renderer = Renderer::new().unwrap();
        renderer.ensure_surface(1920, 400, 96.0).unwrap();

        let mut line = LineState::default();
        let m0 = line.add_memo("今日待办\n☐ 发给客户确认\n☑ 更新版本号\n☐ 检查部署日志".into(), 0);
        let m1 = line.add_memo("常用命令\ncargo test\nCtrl+Alt+N 新建".into(), 1);
        for m in &mut line.memos { m.anim.swing = 0.0; }
        line.set_memo_pinned(&m1, true);
        let m0_ref = line.memos.iter_mut().find(|m| m.id == m0).unwrap();
        (m0_ref.anim.hovered, m0_ref.anim.hover_t) = (true, 1.0);

        for i in 1..=14 {
            let txt = match i {
                12 => "#3B82F6".into(),
                13 => "https://github.com/xscanzm/ClipLine".into(),
                14 => "会议纪要：今天下午三点同步 ClipLine v3.0 验收 🎉".into(),
                _ => format!("剪贴文本条目 #{i} - 支持色块预览与加星固定"),
            };
            line.hang_text(&txt);
        }
        line.text_snippets[0].pinned = true;
        (line.clip_1.anim.swing, line.clip_2.anim.swing) = (0.0, 0.0);
        if let Some(c) = line.clip_1.as_clip_mut() {
            c.multi_select = true;
            c.selected_ids.insert(line.text_snippets[0].id.clone());
            c.selected_ids.insert(line.text_snippets[2].id.clone());
        }
        if let Some(c) = line.clip_2.as_clip_mut() {
            (c.copied_row, c.copied_row_time) = (Some(1), now_unix_secs());
        }
        for (i, (r, g, b)) in [(50, 120, 220), (220, 95, 110), (45, 175, 130)].into_iter().enumerate() {
            let (pw, ph, ow, oh) = if i == 1 { let (bw, bh) = crate::model::calculate_photo_size(1920.0, 160.0); (bw, bh, 1920, 160) } else { (136.0, 92.0, 1920, 1080) };
            line.hang_screenshot(std::path::PathBuf::from(format!(r"C:\tmp\smoke_{i}.png")), make_sample_thumb(r, g, b), pw, ph, ow, oh);
        }
        for s in &mut line.screenshots { s.anim.swing = 0.0; }
        let (s0, s1, s2) = (line.screenshots[0].id.clone(), line.screenshots[1].id.clone(), line.screenshots[2].id.clone());
        line.toggle_star_shot(&s2);
        line.toggle_screenshot_select(&s0);
        if let Some(c) = line.screenshots.iter_mut().find(|c| c.id == s1) { (c.anim.hovered, c.anim.hover_t) = (true, 1.0); }
        if let Some(c) = line.screenshots.iter_mut().find(|c| c.id == s0) { c.anim.copied_time = now_unix_secs(); }

        let now = now_unix_secs();
        renderer.render(&line, 0.0, false, true, Some(&s1), Some(HitPart::Card), now).unwrap();
        let (w, h, pbgra) = renderer.surface.as_ref().unwrap().copy_pbgra();
        std::fs::write(std::env::temp_dir().join("clipline_preview.png"), composite_to_png(&pbgra, w, h, (218.0/255.0, 226.0/255.0, 236.0/255.0))).unwrap();

        renderer.render(&line, 0.0, true, true, Some(&s1), Some(HitPart::ShotCapsuleStitchV), now).unwrap();
        let (w2, h2, pbgra2) = renderer.surface.as_ref().unwrap().copy_pbgra();
        std::fs::write(std::env::temp_dir().join("clipline_preview_dark.png"), composite_to_png(&pbgra2, w2, h2, (24.0/255.0, 29.0/255.0, 38.0/255.0))).unwrap();

        renderer.ensure_surface(1920 * 2, 400 * 2, 192.0).unwrap();
        renderer.render(&line, 0.0, false, true, Some(&s1), Some(HitPart::ShotCapsuleCopy), now).unwrap();
        let (zw, zh, zp) = renderer.surface.as_ref().unwrap().copy_pbgra();
        std::fs::write(std::env::temp_dir().join("clipline_preview_zoom.png"), composite_to_png(&zp, zw, zh, (218.0/255.0, 226.0/255.0, 236.0/255.0))).unwrap();
        unsafe { CoUninitialize(); }
    }

    #[test]
    #[ignore]
    fn bench_release_perf() {
        use std::time::Instant;
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        let dir = std::env::temp_dir().join(format!("clipline_bench3_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let png_1080p = encode_bgra_buffer_to_png(1920, 1080, &vec![160u8; 1920 * 1080 * 4]).unwrap();
        let paths: Vec<_> = (0..10).map(|i| { let p = dir.join(format!("s{i}.png")); std::fs::write(&p, &png_1080p).unwrap(); p }).collect();
        let t0 = Instant::now();
        let (thumb0, pw0, ph0, ow0, oh0) = crate::imaging::load_thumbnail_from_file(&paths[0]).unwrap();
        let thumb_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let mut line = LineState::default();
        for p in &paths { line.hang_screenshot(p.clone(), thumb0.clone(), pw0, ph0, ow0, oh0); }
        for i in 0..20 { line.hang_text(&format!("Sample snippet #{i} https://example.com/path/{i}")); }
        let mut renderer = Renderer::new().unwrap();
        renderer.ensure_surface(1920, 400, 96.0).unwrap();
        let now = now_unix_secs();
        renderer.render(&line, 0.0, false, true, None, None, now).unwrap();
        let frames: Vec<f64> = (0..20).map(|_| { let tf = Instant::now(); renderer.render(&line, 0.0, false, true, None, None, now).unwrap(); tf.elapsed().as_secs_f64() * 1000.0 }).collect();
        let (avg_ms, min_ms) = (frames.iter().sum::<f64>() / frames.len() as f64, frames.iter().copied().fold(f64::INFINITY, f64::min));
        let ts0 = Instant::now();
        let (st_png, _) = crate::imaging::stitch_images(&paths[..5], crate::imaging::StitchDir::Vertical, 1080, 20, 24, 12.0).unwrap();
        let stitch_ms = ts0.elapsed().as_secs_f64() * 1000.0;
        println!("BENCH_V3: thumb_1080p={thumb_ms:.2}ms render_avg={avg_ms:.2}ms render_min={min_ms:.2}ms stitch_5x1080p={stitch_ms:.2}ms stitched_bytes={}", st_png.len());
        let _ = std::fs::remove_dir_all(&dir);
        unsafe { CoUninitialize(); }
    }

    #[test]
    fn layered_window_move_updates_rect() {
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap();
            let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED, windows::core::w!("STATIC"), windows::core::w!("ClipLineMoveTest"), WS_POPUP, 0, -360, 64, 64, None, None, hinst, None).unwrap();
            let mut renderer = Renderer::new().unwrap();
            renderer.ensure_surface(64, 64, 96.0).unwrap();
            renderer.present_layered(hwnd, 0, -360);
            renderer.move_layered(hwnd, 0, 0);
            let mut r2 = Default::default();
            GetWindowRect(hwnd, &mut r2).unwrap();
            assert_eq!(r2.top, 0);
            let _ = DestroyWindow(hwnd);
        }
    }
}
