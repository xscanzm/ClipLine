use crate::model::{
    Card, MemoLineKind, HEADER_HEIGHT, MEMO_ROW_HEIGHT, PIN_ABOVE, PIN_HEIGHT, PIN_OVERLAP,
    PIN_WIDTH, ROW_HEIGHT,
};
use crate::state::LineState;

pub const BASE_PANEL_HEIGHT: f32 = 360.0;
pub const MAX_PANEL_HEIGHT: f32 = 420.0;
pub const ROPE_TOP: f32 = 14.0;
pub const CARD_GAP: f32 = 22.0;

#[derive(Debug, Clone, Copy, Default)] pub struct Pt { pub x: f32, pub y: f32 }
impl Pt { pub const fn new(x: f32, y: f32) -> Self { Self { x, y } } }

#[derive(Debug, Clone, Copy, Default)] pub struct Rect { pub left: f32, pub top: f32, pub right: f32, pub bottom: f32 }
impl Rect {
    pub const fn from_xywh(x: f32, y: f32, w: f32, h: f32) -> Self { Self { left: x, top: y, right: x + w, bottom: y + h } }
    pub fn is_valid(&self) -> bool { self.right > self.left && self.bottom > self.top }
    pub fn width(&self) -> f32 { (self.right - self.left).max(0.0) }
    pub fn height(&self) -> f32 { (self.bottom - self.top).max(0.0) }
    pub fn center_x(&self) -> f32 { (self.left + self.right) * 0.5 }
    pub fn center_y(&self) -> f32 { (self.top + self.bottom) * 0.5 }
    pub fn contains(&self, pt: Pt) -> bool { self.is_valid() && pt.x >= self.left && pt.x <= self.right && pt.y >= self.top && pt.y <= self.bottom }
    pub fn adjusted(&self, dl: f32, dt: f32, dr: f32, db: f32) -> Self { Self { left: self.left + dl, top: self.top + dt, right: self.right + dr, bottom: self.bottom + db } }
}

#[derive(Debug, Clone, Copy)] pub struct Mat2D { pub m11: f32, pub m12: f32, pub m21: f32, pub m22: f32, pub dx: f32, pub dy: f32 }
impl Mat2D {
    pub fn multiply(&self, rhs: &Mat2D) -> Mat2D {
        Mat2D {
            m11: self.m11 * rhs.m11 + self.m21 * rhs.m12, m12: self.m12 * rhs.m11 + self.m22 * rhs.m12,
            m21: self.m11 * rhs.m21 + self.m21 * rhs.m22, m22: self.m12 * rhs.m21 + self.m22 * rhs.m22,
            dx: self.m11 * rhs.dx + self.m21 * rhs.dy + self.dx, dy: self.m12 * rhs.dx + self.m22 * rhs.dy + self.dy,
        }
    }
    pub fn translate(dx: f32, dy: f32) -> Mat2D { Mat2D { m11: 1.0, m12: 0.0, m21: 0.0, m22: 1.0, dx, dy } }
    pub fn rotate_deg(deg: f32) -> Mat2D { let (s, c) = deg.to_radians().sin_cos(); Mat2D { m11: c, m12: s, m21: -s, m22: c, dx: 0.0, dy: 0.0 } }
    pub fn scale(m11: f32, m22: f32) -> Mat2D { Mat2D { m11, m12: 0.0, m21: 0.0, m22, dx: 0.0, dy: 0.0 } }
    pub fn map(&self, p: Pt) -> Pt { Pt { x: self.m11 * p.x + self.m21 * p.y + self.dx, y: self.m12 * p.x + self.m22 * p.y + self.dy } }
    pub fn invert(&self) -> Option<Mat2D> {
        let det = self.m11 * self.m22 - self.m21 * self.m12;
        if det.abs() < 1e-6 { return None; }
        let inv = 1.0 / det;
        let (m11, m12, m21, m22) = (self.m22 * inv, -self.m12 * inv, -self.m21 * inv, self.m11 * inv);
        Some(Mat2D { m11, m12, m21, m22, dx: -(m11 * self.dx + m21 * self.dy), dy: -(m12 * self.dx + m22 * self.dy) })
    }
}

pub fn sag_amount(width: f32) -> f32 { (width * 0.016).min(28.0) }

pub fn rope_y_at(x: f32, width: f32, impulse: f32) -> f32 {
    if width <= 0.0 { return ROPE_TOP; }
    let f = (x / width).clamp(0.0, 1.0);
    ROPE_TOP + 4.0 * (sag_amount(width) + impulse) * f * (1.0 - f)
}

pub fn get_card_target_xs(cards: &[&Card], width: f32, scroll_x: f32) -> Vec<f32> {
    if cards.is_empty() { return Vec::new(); }
    let mut xs = Vec::with_capacity(cards.len());
    let mut cur = 0.0f32;
    for (i, c) in cards.iter().enumerate() {
        if i > 0 { cur += CARD_GAP; }
        xs.push(cur + c.card_w * 0.5);
        cur += c.card_w;
    }
    let offset = if cur <= width - 220.0 { (width - cur) * 0.5 } else { 160.0 + scroll_x };
    for x in &mut xs { *x += offset; }
    xs
}

pub fn get_scroll_bounds(cards: &[&Card], width: f32) -> (f32, f32) {
    if cards.is_empty() { return (0.0, 0.0); }
    let total_w: f32 = cards.iter().map(|c| c.card_w).sum::<f32>() + (cards.len().saturating_sub(1) as f32) * CARD_GAP;
    if total_w <= width - 220.0 { (0.0, 0.0) } else { ((width - 160.0) - (160.0 + total_w), 0.0) }
}

pub fn sync_card_anchors(state: &mut LineState, width: f32, scroll_x: f32) {
    let positions = get_card_target_xs(&state.visible_cards(), width, scroll_x);
    for (idx, card) in state.visible_cards_mut().into_iter().enumerate() {
        if !card.anim.falling {
            let tx = *positions.get(idx).unwrap_or(&(width * 0.5));
            card.anim.anchor_x.get_or_insert(tx);
            card.anim.target_x = Some(tx);
        }
    }
}

#[derive(Debug, Clone)]
pub struct CardLayout { pub transform: Mat2D, pub card_rect: Rect, pub cross_rect: Rect, pub anchor: Pt }

pub fn compute_card_layouts(cards: &[&Card], width: f32, scroll_x: f32, rope_impulse: f32) -> Vec<CardLayout> {
    let positions = get_card_target_xs(cards, width, scroll_x);
    cards.iter().enumerate().map(|(idx, item)| {
        let anchor_x = item.anim.anchor_x.unwrap_or_else(|| *positions.get(idx).unwrap_or(&(width * 0.5)));
        let anchor_y = rope_y_at(anchor_x, width, rope_impulse);
        let card_top = anchor_y + (PIN_HEIGHT - PIN_OVERLAP) - PIN_ABOVE;
        let card_left = anchor_x - item.card_w * 0.5;
        let card_rect = Rect::from_xywh(card_left, card_top, item.card_w, item.card_h);
        let cross_rect = if item.is_clip() || item.is_memo() {
            Rect::from_xywh(card_left + item.card_w - 20.0, card_top + 3.5, 16.0, 16.0)
        } else {
            Rect::from_xywh(card_left + 5.0, card_top + 5.0, 22.0, 22.0)
        };
        let mut t = Mat2D::translate(anchor_x, anchor_y);
        if item.anim.falling {
            let e = item.anim.fall_progress.powi(3);
            t = t.multiply(&Mat2D::translate(0.0, 520.0 * e))
                 .multiply(&Mat2D::rotate_deg(item.anim.tilt + (item.anim.tilt * 7.0 + 20.0) * e));
        } else {
            let s = item.anim.press_scale * (1.0 + 0.036 * item.anim.hover_t);
            t = t.multiply(&Mat2D::rotate_deg(item.anim.tilt + item.anim.swing)).multiply(&Mat2D::scale(s, s));
        }
        CardLayout { transform: t.multiply(&Mat2D::translate(-anchor_x, -anchor_y)), card_rect, cross_rect, anchor: Pt::new(anchor_x, anchor_y) }
    }).collect()
}

pub fn compute_panel_metrics(cards: &[&Card], layouts: &[CardLayout], has_selected_shots: bool) -> (f32, f32) {
    let mut max_bottom = 260.0_f32;
    for (c, lay) in cards.iter().zip(layouts.iter()).filter(|(c, _)| !c.anim.falling) {
        let extra = if c.is_clip() && c.as_clip().is_some_and(|d| !d.selected_ids.is_empty()) { 42.0 } else { 36.0 };
        max_bottom = max_bottom.max(lay.card_rect.bottom + extra);
    }
    let shot_capsule_y = (max_bottom + 6.0).clamp(296.0, MAX_PANEL_HEIGHT - 44.0);
    let needed = if has_selected_shots { shot_capsule_y + 44.0 } else { max_bottom + 18.0 };
    (needed.clamp(BASE_PANEL_HEIGHT, MAX_PANEL_HEIGHT), shot_capsule_y)
}

pub fn get_top_pills_rects(width: f32, rope_impulse: f32, has_search: bool) -> (Rect, Rect) {
    let y = rope_y_at(58.0, width, rope_impulse) + 12.0;
    let new_memo = Rect::from_xywh(16.0, y, 74.0, 28.0);
    (new_memo, Rect::from_xywh(new_memo.right + 8.0, y, if has_search { 118.0 } else { 32.0 }, 28.0))
}

pub fn get_scroll_arrow_rects(cards: &[&Card], width: f32, scroll_x: f32, panel_h: f32) -> (Rect, Rect) {
    let (min_s, max_s) = get_scroll_bounds(cards, width);
    if (min_s - max_s).abs() < 1.0 { return (Rect::default(), Rect::default()); }
    let cy = panel_h * 0.42;
    (
        if scroll_x < max_s - 2.0 { Rect::from_xywh(14.0, cy - 15.0, 30.0, 30.0) } else { Rect::default() },
        if scroll_x > min_s + 2.0 { Rect::from_xywh(width - 44.0, cy - 15.0, 30.0, 30.0) } else { Rect::default() },
    )
}

pub fn get_memo_header_buttons(cr: Rect) -> (Rect, Rect, Rect) {
    let y = cr.top + 3.5;
    (Rect::from_xywh(cr.right - 58.0, y, 16.0, 16.0), Rect::from_xywh(cr.right - 39.0, y, 16.0, 16.0), Rect::from_xywh(cr.right - 20.0, y, 16.0, 16.0))
}

pub fn get_memo_body_rect(cr: Rect) -> Rect {
    Rect::from_xywh(cr.left + 8.0, cr.top + HEADER_HEIGHT + 4.0, cr.width() - 16.0, (cr.height() - HEADER_HEIGHT - 12.0).max(20.0))
}

pub fn hit_test_memo_checkbox(item: &Card, local_pt: Pt, cr: Rect) -> Option<usize> {
    let memo = item.as_memo()?;
    let body = get_memo_body_rect(cr);
    if !body.contains(local_pt) { return None; }
    let max_rows = (body.height() / MEMO_ROW_HEIGHT).floor().max(1.0) as usize;
    memo.lines.iter().take(max_rows).enumerate().find_map(|(vi, line)| {
        matches!(line.kind, MemoLineKind::Todo { .. })
            .then(|| Rect::from_xywh(body.left - 2.0, body.top + vi as f32 * MEMO_ROW_HEIGHT + 1.0, 18.0, MEMO_ROW_HEIGHT - 2.0))
            .filter(|r| r.contains(local_pt))
            .map(|_| line.line_idx)
    })
}

pub fn get_shot_overlay_rects(cr: Rect) -> (Rect, Rect, Rect, Rect) {
    let bot_y = (cr.bottom - 23.0).max(cr.top + 29.0);
    (
        Rect::from_xywh(cr.right - 23.0, cr.top + 5.0, 18.0, 18.0),
        Rect::from_xywh(cr.left + 5.0, bot_y, 18.0, 18.0),
        Rect::from_xywh(cr.right - 45.0, bot_y, 18.0, 18.0),
        Rect::from_xywh(cr.right - 23.0, bot_y, 18.0, 18.0),
    )
}

pub fn get_clip_header_buttons(item: &Card, cr: Rect) -> (Rect, Rect) {
    let Some(clip) = item.as_clip() else { return (Rect::default(), Rect::default()) };
    if !clip.multi_select {
        (Rect::from_xywh(cr.right - 66.0, cr.top + 3.5, 46.0, 17.0), Rect::default())
    } else {
        let quit = Rect::from_xywh(cr.right - 50.0, cr.top + 3.5, 30.0, 17.0);
        (Rect::from_xywh(quit.left - 33.0, cr.top + 3.5, 30.0, 17.0), quit)
    }
}

pub fn get_clip_capsule_rects(item: &Card, cr: Rect) -> (Rect, Rect, Rect) {
    if item.as_clip().is_none_or(|c| c.selected_ids.is_empty()) {
        return Default::default();
    }
    let (h, w_copy, w_close, tot_w) = (28.0, 116.0, 24.0, 146.0);
    let (x, y) = (cr.center_x() - tot_w * 0.5, cr.bottom + 8.0);
    (Rect::from_xywh(x, y, tot_w, h), Rect::from_xywh(x, y, w_copy, h), Rect::from_xywh(x + tot_w - w_close, y, w_close, h))
}

pub fn get_shot_capsule_rects(selected_count: usize, width: f32, y: f32) -> (Rect, Rect, Rect, Rect, Rect) {
    if selected_count == 0 { return Default::default(); }
    let (h, w_copy, w_sv, w_sh, w_close, tot_w) = (32.0, 116.0, 68.0, 68.0, 28.0, 296.0);
    let x = (width - tot_w) * 0.5;
    let r_cp = Rect::from_xywh(x, y, w_copy, h);
    let r_sv = Rect::from_xywh(r_cp.right + 5.0, y, w_sv, h);
    let r_sh = Rect::from_xywh(r_sv.right + 5.0, y, w_sh, h);
    (Rect::from_xywh(x, y, tot_w, h), r_cp, r_sv, r_sh, Rect::from_xywh(x + tot_w - w_close, y, w_close, h))
}

pub fn get_list_rect(cr: Rect) -> Rect {
    Rect::from_xywh(cr.left + 4.0, cr.top + HEADER_HEIGHT, cr.width() - 8.0, cr.height() - HEADER_HEIGHT - 6.0)
}

pub fn get_row_rect(scroll_y: f32, row_idx: usize, cr: Rect) -> Rect {
    let lr = get_list_rect(cr);
    Rect::from_xywh(lr.left, lr.top + row_idx as f32 * ROW_HEIGHT - scroll_y, lr.width(), ROW_HEIGHT)
}

pub fn hit_test_row(card: &Card, row_count: usize, local_pt: Pt, cr: Rect) -> (Option<usize>, bool, bool) {
    let Some(clip) = card.as_clip() else { return (None, false, false) };
    let lr = get_list_rect(cr);
    if row_count == 0 || !lr.contains(local_pt) { return (None, false, false); }
    let off_y = (local_pt.y - lr.top) + clip.scroll_y;
    if off_y < 0.0 { return (None, false, false); }
    let row_idx = (off_y / ROW_HEIGHT) as usize;
    if row_idx >= row_count { return (None, false, false); }
    let rr = get_row_rect(clip.scroll_y, row_idx, cr);
    let is_del = Rect::from_xywh(rr.right - 18.0, rr.top + 3.0, 16.0, 16.0).contains(local_pt);
    let is_pin = !is_del && Rect::from_xywh(rr.right - 36.0, rr.top + 3.0, 16.0, 16.0).contains(local_pt);
    (Some(row_idx), is_del, is_pin)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitPart {
    NewMemoBtn, SearchBtn, ScrollLeft, ScrollRight,
    ShotCapsuleCopy, ShotCapsuleStitchV, ShotCapsuleStitchH, ShotCapsuleClose, ShotCapsule,
    ClipCapsuleCopy, ClipCapsuleClose, ClipCapsule,
    ClipBtnSelect, ClipBtnAll, ClipBtnExit,
    MemoBtnPin, MemoBtnCopy, MemoCheckbox,
    ShotCheck, ShotQuickLook, ShotStar, ShotPin, Cross, Card,
}

#[derive(Debug, Clone)]
pub struct HitResult { pub card_id: Option<String>, pub part: HitPart, pub row_idx: Option<usize>, pub is_row_del: bool, pub is_row_pin: bool }

fn hit_with(card_id: Option<&str>, part: HitPart, row_idx: Option<usize>, is_row_del: bool, is_row_pin: bool) -> HitResult {
    HitResult { card_id: card_id.map(str::to_string), part, row_idx, is_row_del, is_row_pin }
}
fn hit_only(part: HitPart) -> HitResult { hit_with(None, part, None, false, false) }
fn hit_card(id: &str, part: HitPart) -> HitResult { hit_with(Some(id), part, None, false, false) }

#[allow(clippy::too_many_arguments)]
pub fn hit_test(pt: Pt, state: &LineState, cards: &[&Card], layouts: &[CardLayout], width: f32, scroll_x: f32, panel_h: f32, shot_capsule_y: f32) -> Option<HitResult> {
    let (new_memo_r, search_r) = get_top_pills_rects(width, state.rope_impulse, state.is_filtering());
    if new_memo_r.contains(pt) { return Some(hit_only(HitPart::NewMemoBtn)); }
    if search_r.contains(pt) { return Some(hit_only(HitPart::SearchBtn)); }
    let (arrow_l, arrow_r) = get_scroll_arrow_rects(cards, width, scroll_x, panel_h);
    if arrow_l.contains(pt) { return Some(hit_only(HitPart::ScrollLeft)); }
    if arrow_r.contains(pt) { return Some(hit_only(HitPart::ScrollRight)); }

    let sel_shots = state.get_selected_screenshot_count();
    let (tot_s, cp_s, sv_s, sh_s, cl_s) = get_shot_capsule_rects(sel_shots, width, shot_capsule_y);
    if tot_s.contains(pt) {
        return Some(hit_only([(cp_s, HitPart::ShotCapsuleCopy), (sv_s, HitPart::ShotCapsuleStitchV), (sh_s, HitPart::ShotCapsuleStitchH), (cl_s, HitPart::ShotCapsuleClose)]
            .into_iter().find(|(r, _)| r.contains(pt)).map_or(HitPart::ShotCapsule, |(_, p)| p)));
    }
    let (c1_len, c2_len) = (state.page_snippets(0).len(), state.page_snippets(1).len());
    for (it, lay) in cards.iter().zip(layouts.iter()).rev().filter(|(c, _)| !c.anim.falling) {
        let Some(inv) = lay.transform.invert() else { continue };
        let lp = inv.map(pt);
        if it.is_clip() {
            let (tot_c, cp_c, cl_c) = get_clip_capsule_rects(it, lay.card_rect);
            if tot_c.contains(lp) { return Some(hit_card(&it.id, if cp_c.contains(lp) { HitPart::ClipCapsuleCopy } else if cl_c.contains(lp) { HitPart::ClipCapsuleClose } else { HitPart::ClipCapsule })); }
            let (b1, b2) = get_clip_header_buttons(it, lay.card_rect);
            if b1.contains(lp) { return Some(hit_card(&it.id, if it.as_clip().is_some_and(|c| c.multi_select) { HitPart::ClipBtnAll } else { HitPart::ClipBtnSelect })); }
            if b2.contains(lp) { return Some(hit_card(&it.id, HitPart::ClipBtnExit)); }
        }
        if lay.cross_rect.contains(lp) && (it.anim.hovered || it.is_clip() || it.is_memo()) { return Some(hit_card(&it.id, HitPart::Cross)); }
        if let Some(shot) = it.as_shot() {
            let (chk_r, ql_r, star_r, pin_r) = get_shot_overlay_rects(lay.card_rect);
            if (it.anim.hovered || shot.selected_order.is_some() || sel_shots > 0) && chk_r.contains(lp) { return Some(hit_card(&it.id, HitPart::ShotCheck)); }
            if it.anim.hovered && ql_r.contains(lp) { return Some(hit_card(&it.id, HitPart::ShotQuickLook)); }
            if (it.anim.hovered || shot.starred) && star_r.contains(lp) { return Some(hit_card(&it.id, HitPart::ShotStar)); }
            if (it.anim.hovered || shot.pinned_desktop) && pin_r.contains(lp) { return Some(hit_card(&it.id, HitPart::ShotPin)); }
        }
        if it.is_memo() {
            let (pin_r, cp_r, _) = get_memo_header_buttons(lay.card_rect);
            if pin_r.contains(lp) { return Some(hit_card(&it.id, HitPart::MemoBtnPin)); }
            if cp_r.contains(lp) { return Some(hit_card(&it.id, HitPart::MemoBtnCopy)); }
        }
        if lay.card_rect.contains(lp) {
            if let Some(clip) = it.as_clip() {
                let (ri, del, pin) = hit_test_row(it, if clip.page_index == 0 { c1_len } else { c2_len }, lp, lay.card_rect);
                return Some(hit_with(Some(&it.id), HitPart::Card, ri, del, pin));
            }
            if it.is_memo() {
                if let Some(li) = hit_test_memo_checkbox(it, lp, lay.card_rect) { return Some(hit_with(Some(&it.id), HitPart::MemoCheckbox, Some(li), false, false)); }
            }
            return Some(hit_card(&it.id, HitPart::Card));
        }
        if Rect::from_xywh(lay.anchor.x - PIN_WIDTH * 0.5, lay.card_rect.top - PIN_HEIGHT + PIN_OVERLAP, PIN_WIDTH, PIN_HEIGHT).contains(lp) { return Some(hit_card(&it.id, HitPart::Card)); }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ThumbBitmap;
    use std::path::PathBuf;

    #[test]
    fn mat2d_invert_roundtrip() {
        let t = Mat2D::translate(500.0, 30.0).multiply(&Mat2D::rotate_deg(12.5)).multiply(&Mat2D::scale(1.035, 1.035)).multiply(&Mat2D::translate(-500.0, -30.0));
        let m = t.invert().unwrap().map(t.map(Pt::new(432.0, 128.0)));
        assert!((m.x - 432.0).abs() < 1e-3 && (m.y - 128.0).abs() < 1e-3);
    }

    #[test]
    fn centering_dynamic_panel_height_and_no_overlap() {
        let mut line = LineState::default();
        for i in 0..10 { line.hang_text(&format!("Line {i}")); }
        (line.clip_1.anim.tilt, line.clip_1.anim.swing) = (0.0, 0.0);
        let cards = line.visible_cards();
        let layouts = compute_card_layouts(&cards, 1920.0, 0.0, 0.0);
        assert!((layouts[0].anchor.x - 960.0).abs() < 0.1);
        let (ph, cap_y) = compute_panel_metrics(&cards, &layouts, true);
        assert!(cap_y > layouts[0].card_rect.bottom && ph >= cap_y + 40.0);

        let dummy = ThumbBitmap { width: 8, height: 8, bgra: vec![255; 256] };
        let (s1, _) = line.hang_screenshot(PathBuf::from("a.png"), dummy.clone(), 136.0, 100.0, 100, 80);
        let (s2, _) = line.hang_screenshot(PathBuf::from("b.png"), dummy, 136.0, 100.0, 100, 80);
        line.toggle_screenshot_select(s1.as_ref().unwrap());
        line.toggle_screenshot_select(s2.as_ref().unwrap());
        let cards2 = line.visible_cards();
        let lays2 = compute_card_layouts(&cards2, 1920.0, 0.0, 0.0);
        let (ph2, cap_y2) = compute_panel_metrics(&cards2, &lays2, true);
        let (_, cp, sv, sh, cl) = get_shot_capsule_rects(2, 1920.0, cap_y2);
        assert_eq!(hit_test(Pt::new(cp.center_x(), cp.center_y()), &line, &cards2, &lays2, 1920.0, 0.0, ph2, cap_y2).unwrap().part, HitPart::ShotCapsuleCopy);
        assert_eq!(hit_test(Pt::new(sv.center_x(), sv.center_y()), &line, &cards2, &lays2, 1920.0, 0.0, ph2, cap_y2).unwrap().part, HitPart::ShotCapsuleStitchV);
        assert_eq!(hit_test(Pt::new(sh.center_x(), sh.center_y()), &line, &cards2, &lays2, 1920.0, 0.0, ph2, cap_y2).unwrap().part, HitPart::ShotCapsuleStitchH);
        assert_eq!(hit_test(Pt::new(cl.center_x(), cl.center_y()), &line, &cards2, &lays2, 1920.0, 0.0, ph2, cap_y2).unwrap().part, HitPart::ShotCapsuleClose);
    }

    #[test]
    fn memo_buttons_and_checkbox_hit_tests() {
        let mut line = LineState::default();
        let memo_id = line.add_memo("主题\n☐ 买咖啡\n☑ 回邮件".into(), 0);
        (line.memos[0].anim.tilt, line.memos[0].anim.swing) = (0.0, 0.0);
        let cards = line.visible_cards();
        let layouts = compute_card_layouts(&cards, 1920.0, 0.0, 0.0);
        let (pin_r, copy_r, close_r) = get_memo_header_buttons(layouts[0].card_rect);
        let (ph, cap_y) = compute_panel_metrics(&cards, &layouts, false);

        assert_eq!(hit_test(Pt::new(pin_r.center_x(), pin_r.center_y()), &line, &cards, &layouts, 1920.0, 0.0, ph, cap_y).unwrap().card_id.as_deref(), Some(memo_id.as_str()));
        assert_eq!(hit_test(Pt::new(copy_r.center_x(), copy_r.center_y()), &line, &cards, &layouts, 1920.0, 0.0, ph, cap_y).unwrap().part, HitPart::MemoBtnCopy);
        assert_eq!(hit_test(Pt::new(close_r.center_x(), close_r.center_y()), &line, &cards, &layouts, 1920.0, 0.0, ph, cap_y).unwrap().part, HitPart::Cross);

        let body = get_memo_body_rect(layouts[0].card_rect);
        let h_chk = hit_test(Pt::new(body.left + 6.0, body.top + MEMO_ROW_HEIGHT * 1.5), &line, &cards, &layouts, 1920.0, 0.0, ph, cap_y).unwrap();
        assert_eq!((h_chk.part, h_chk.row_idx), (HitPart::MemoCheckbox, Some(1)));
    }

    #[test]
    fn short_and_narrow_shots_have_non_overlapping_buttons() {
        use crate::model::calculate_photo_size;
        let overlaps = |a: Rect, b: Rect| a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top;
        for (ow, oh) in [(1920.0, 100.0), (100.0, 1920.0), (1920.0, 1080.0), (200.0, 200.0)] {
            let (pw, ph) = calculate_photo_size(ow, oh);
            let mut line = LineState::default();
            let (id, _) = line.hang_screenshot(PathBuf::from(r"C:\tmp\edge.png"), ThumbBitmap { width: 4, height: 4, bgra: vec![0; 64] }, pw, ph, ow as u32, oh as u32);
            let id = id.unwrap();
            (line.screenshots[0].anim.tilt, line.screenshots[0].anim.swing, line.screenshots[0].anim.hovered) = (0.0, 0.0, true);
            let cards = line.visible_cards();
            let layouts = compute_card_layouts(&cards, 1920.0, 0.0, 0.0);
            let (chk, ql, star, pin) = get_shot_overlay_rects(layouts[0].card_rect);
            let btns = [layouts[0].cross_rect, chk, ql, star, pin];
            for i in 0..btns.len() {
                for j in (i + 1)..btns.len() {
                    assert!(!overlaps(btns[i], btns[j]), "buttons {i} and {j} overlap for {ow}x{oh}: {:?} vs {:?}", btns[i], btns[j]);
                }
            }
            let (ph_m, cap_y) = compute_panel_metrics(&cards, &layouts, false);
            assert_eq!(hit_test(Pt::new(layouts[0].cross_rect.center_x(), layouts[0].cross_rect.center_y()), &line, &cards, &layouts, 1920.0, 0.0, ph_m, cap_y).unwrap().part, HitPart::Cross);
            assert_eq!(hit_test(Pt::new(star.center_x(), star.center_y()), &line, &cards, &layouts, 1920.0, 0.0, ph_m, cap_y).unwrap().part, HitPart::ShotStar);
            let _ = id;
        }
    }
}
