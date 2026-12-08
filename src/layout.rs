use crate::memo::{parse_memo_lines, MemoLineKind};
use crate::model::{
    CardItem, HEADER_HEIGHT, MEMO_ROW_HEIGHT, PIN_ABOVE, PIN_HEIGHT, PIN_OVERLAP, PIN_WIDTH,
    ROW_HEIGHT,
};
use crate::state::LineState;

pub const PANEL_HEIGHT: f32 = 360.0;
pub const ROPE_TOP: f32 = 14.0;
pub const CARD_GAP: f32 = 22.0;

#[derive(Debug, Clone, Copy, Default)]
pub struct Pt {
    pub x: f32,
    pub y: f32,
}

impl Pt {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Rect {
    pub const fn from_xywh(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        }
    }

    pub fn is_valid(&self) -> bool {
        self.right > self.left && self.bottom > self.top
    }

    pub fn width(&self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    pub fn height(&self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }

    pub fn center_x(&self) -> f32 {
        (self.left + self.right) * 0.5
    }

    pub fn center_y(&self) -> f32 {
        (self.top + self.bottom) * 0.5
    }

    pub fn contains(&self, pt: Pt) -> bool {
        self.is_valid()
            && pt.x >= self.left
            && pt.x <= self.right
            && pt.y >= self.top
            && pt.y <= self.bottom
    }

    pub fn adjusted(&self, dl: f32, dt: f32, dr: f32, db: f32) -> Self {
        Self {
            left: self.left + dl,
            top: self.top + dt,
            right: self.right + dr,
            bottom: self.bottom + db,
        }
    }
}

/// 2D affine matrix in column-vector convention:
/// x' = m11*x + m21*y + dx
/// y' = m12*x + m22*y + dy
#[derive(Debug, Clone, Copy)]
pub struct Mat2D {
    pub m11: f32,
    pub m12: f32,
    pub m21: f32,
    pub m22: f32,
    pub dx: f32,
    pub dy: f32,
}

impl Mat2D {
    #[allow(dead_code)]
    pub const fn identity() -> Self {
        Self {
            m11: 1.0,
            m12: 0.0,
            m21: 0.0,
            m22: 1.0,
            dx: 0.0,
            dy: 0.0,
        }
    }

    pub fn multiply(&self, rhs: &Mat2D) -> Mat2D {
        Mat2D {
            m11: self.m11 * rhs.m11 + self.m21 * rhs.m12,
            m12: self.m12 * rhs.m11 + self.m22 * rhs.m12,
            m21: self.m11 * rhs.m21 + self.m21 * rhs.m22,
            m22: self.m12 * rhs.m21 + self.m22 * rhs.m22,
            dx: self.m11 * rhs.dx + self.m21 * rhs.dy + self.dx,
            dy: self.m12 * rhs.dx + self.m22 * rhs.dy + self.dy,
        }
    }

    pub fn translate(tx: f32, ty: f32) -> Mat2D {
        Mat2D {
            m11: 1.0,
            m12: 0.0,
            m21: 0.0,
            m22: 1.0,
            dx: tx,
            dy: ty,
        }
    }

    pub fn rotate_deg(deg: f32) -> Mat2D {
        let rad = deg.to_radians();
        let (s, c) = rad.sin_cos();
        Mat2D {
            m11: c,
            m12: s,
            m21: -s,
            m22: c,
            dx: 0.0,
            dy: 0.0,
        }
    }

    pub fn scale(sx: f32, sy: f32) -> Mat2D {
        Mat2D {
            m11: sx,
            m12: 0.0,
            m21: 0.0,
            m22: sy,
            dx: 0.0,
            dy: 0.0,
        }
    }

    pub fn map(&self, p: Pt) -> Pt {
        Pt {
            x: self.m11 * p.x + self.m21 * p.y + self.dx,
            y: self.m12 * p.x + self.m22 * p.y + self.dy,
        }
    }

    pub fn invert(&self) -> Option<Mat2D> {
        let det = self.m11 * self.m22 - self.m21 * self.m12;
        if det.abs() < 1e-6 {
            return None;
        }
        let inv_det = 1.0 / det;
        let m11 = self.m22 * inv_det;
        let m12 = -self.m12 * inv_det;
        let m21 = -self.m21 * inv_det;
        let m22 = self.m11 * inv_det;
        let dx = -(m11 * self.dx + m21 * self.dy);
        let dy = -(m12 * self.dx + m22 * self.dy);
        Some(Mat2D { m11, m12, m21, m22, dx, dy })
    }
}

pub fn sag_amount(width: f32) -> f32 {
    (width * 0.016).min(28.0)
}

pub fn rope_y_at(x: f32, width: f32) -> f32 {
    if width <= 0.0 {
        return ROPE_TOP;
    }
    let f = x / width;
    ROPE_TOP + 4.0 * sag_amount(width) * f * (1.0 - f)
}

pub fn get_card_positions(cards: &[&CardItem], width: f32, scroll_x: f32) -> Vec<f32> {
    let count = cards.len();
    if count == 0 {
        return Vec::new();
    }
    let mut rel_x = vec![0.0_f32; count];
    rel_x[0] = cards[0].card_w * 0.5;
    for i in 1..count {
        let dist = cards[i - 1].card_w * 0.5 + cards[i].card_w * 0.5 + CARD_GAP;
        rel_x[i] = rel_x[i - 1] + dist;
    }

    let total_w = (rel_x[count - 1] + cards[count - 1].card_w * 0.5) - (rel_x[0] - cards[0].card_w * 0.5);
    if total_w <= width - 200.0 {
        let start_x = (width - total_w) * 0.5 + cards[0].card_w * 0.5;
        (0..count).map(|i| start_x + (rel_x[i] - rel_x[0])).collect()
    } else {
        let start_margin = 130.0 + cards[0].card_w * 0.5;
        (0..count).map(|i| start_margin + (rel_x[i] - rel_x[0]) + scroll_x).collect()
    }
}

pub fn get_scroll_bounds(cards: &[&CardItem], width: f32) -> (f32, f32) {
    if cards.is_empty() {
        return (0.0, 0.0);
    }
    let sum_w: f32 = cards.iter().map(|c| c.card_w).sum();
    let total_w = sum_w + (cards.len().saturating_sub(1) as f32) * CARD_GAP;
    if total_w <= width - 200.0 {
        return (0.0, 0.0);
    }
    let start_margin = 130.0;
    let min_scroll = (width - start_margin) - (start_margin + total_w);
    (min_scroll, 0.0)
}

#[derive(Debug, Clone)]
pub struct CardLayout {
    #[allow(dead_code)]
    pub card_id: String,
    pub transform: Mat2D,
    pub card_rect: Rect,
    pub cross_rect: Rect,
    pub anchor: Pt,
}

pub fn compute_card_layouts(cards: &[&CardItem], width: f32, scroll_x: f32) -> Vec<CardLayout> {
    let positions = get_card_positions(cards, width, scroll_x);
    let mut out = Vec::with_capacity(cards.len());
    for (idx, item) in cards.iter().enumerate() {
        let anchor_x = if item.falling {
            item.anchor_x.unwrap_or_else(|| *positions.get(idx).unwrap_or(&(width * 0.5)))
        } else {
            *positions.get(idx).unwrap_or(&(width * 0.5))
        };
        let anchor_y = rope_y_at(anchor_x, width);
        let card_top = anchor_y + (PIN_HEIGHT - PIN_OVERLAP) - PIN_ABOVE;
        let card_left = anchor_x - item.card_w * 0.5;
        let card_rect = Rect::from_xywh(card_left, card_top, item.card_w, item.card_h);
        let cross_rect = if item.is_note() || item.is_memo() {
            Rect::from_xywh(card_left + item.card_w - 20.0, card_top + 3.5, 16.0, 16.0)
        } else {
            Rect::from_xywh(card_left + 5.0, card_top + 5.0, 22.0, 22.0)
        };

        let mut t = Mat2D::translate(anchor_x, anchor_y);
        if item.falling {
            let p = item.fall_progress;
            let e = p * p * p;
            let fall_y = 520.0 * e;
            let extra_rot = item.tilt + (item.tilt * 7.0 + 20.0) * e;
            t = t
                .multiply(&Mat2D::translate(0.0, fall_y))
                .multiply(&Mat2D::rotate_deg(extra_rot));
        } else {
            let total_rot = item.tilt + item.swing;
            let hover_scale = if item.hovered && !item.pressed { 1.035 } else { 1.0 };
            let scale = item.press_scale * hover_scale;
            t = t
                .multiply(&Mat2D::rotate_deg(total_rot))
                .multiply(&Mat2D::scale(scale, scale));
        }
        t = t.multiply(&Mat2D::translate(-anchor_x, -anchor_y));

        out.push(CardLayout {
            card_id: item.id.clone(),
            transform: t,
            card_rect,
            cross_rect,
            anchor: Pt::new(anchor_x, anchor_y),
        });
    }
    out
}

pub fn sync_card_anchors(state: &mut LineState, width: f32, scroll_x: f32) {
    let cards = state.visible_cards();
    let positions = get_card_positions(&cards, width, scroll_x);
    let ids_and_pos: Vec<(String, f32)> = cards
        .iter()
        .enumerate()
        .filter(|(_, c)| !c.falling)
        .map(|(i, c)| (c.id.clone(), *positions.get(i).unwrap_or(&(width * 0.5))))
        .collect();

    for (id, ax) in ids_and_pos {
        if let Some(c) = state.find_card_mut(&id) {
            c.anchor_x = Some(ax);
        }
    }
}

pub fn get_new_memo_btn_rect(width: f32) -> Rect {
    let x = 18.0;
    let y = rope_y_at(58.0, width) + 12.0;
    Rect::from_xywh(x, y, 78.0, 28.0)
}

pub fn get_memo_header_buttons(card_rect: Rect) -> (Rect, Rect, Rect) {
    let y = card_rect.top + 3.5;
    let close = Rect::from_xywh(card_rect.right - 20.0, y, 16.0, 16.0);
    let copy = Rect::from_xywh(close.left - 19.0, y, 16.0, 16.0);
    let pin = Rect::from_xywh(copy.left - 19.0, y, 16.0, 16.0);
    (pin, copy, close)
}

pub fn get_memo_body_rect(card_rect: Rect) -> Rect {
    Rect::from_xywh(
        card_rect.left + 8.0,
        card_rect.top + HEADER_HEIGHT + 4.0,
        card_rect.width() - 16.0,
        (card_rect.height() - HEADER_HEIGHT - 12.0).max(20.0),
    )
}

pub fn hit_test_memo_checkbox(item: &CardItem, local_pt: Pt, card_rect: Rect) -> Option<usize> {
    if !item.is_memo() {
        return None;
    }
    let body = get_memo_body_rect(card_rect);
    if !body.contains(local_pt) {
        return None;
    }
    let lines = parse_memo_lines(&item.memo_content);
    let max_rows = (body.height() / MEMO_ROW_HEIGHT).floor().max(1.0) as usize;
    for (vis_idx, line) in lines.iter().take(max_rows).enumerate() {
        if matches!(line.kind, MemoLineKind::Todo { .. }) {
            let row_y = body.top + (vis_idx as f32) * MEMO_ROW_HEIGHT;
            let hit_box = Rect::from_xywh(body.left - 2.0, row_y + 1.0, 18.0, MEMO_ROW_HEIGHT - 2.0);
            if hit_box.contains(local_pt) {
                return Some(line.line_idx);
            }
        }
    }
    None
}

pub fn get_shot_check_rect(card_rect: Rect) -> Rect {
    Rect::from_xywh(card_rect.right - 23.0, card_rect.top + 5.0, 18.0, 18.0)
}

pub fn get_note_header_buttons(item: &CardItem, card_rect: Rect) -> (Rect, Rect) {
    if !item.is_note() {
        return (Rect::default(), Rect::default());
    }
    if !item.multi_select_mode {
        let btn_w = 46.0;
        let btn1 = Rect::from_xywh(card_rect.right - 20.0 - btn_w, card_rect.top + 3.5, btn_w, 17.0);
        (btn1, Rect::default())
    } else {
        let btn_w = 30.0;
        let btn_quit = Rect::from_xywh(card_rect.right - 20.0 - btn_w, card_rect.top + 3.5, btn_w, 17.0);
        let btn_all = Rect::from_xywh(btn_quit.left - btn_w - 3.0, card_rect.top + 3.5, btn_w, 17.0);
        (btn_all, btn_quit)
    }
}

pub fn get_note_capsule_rects(item: &CardItem, card_rect: Rect) -> (Rect, Rect, Rect) {
    if !item.is_note() || item.selected_snippet_ids.is_empty() {
        return (Rect::default(), Rect::default(), Rect::default());
    }
    let h = 28.0;
    let w_copy = 116.0;
    let w_close = 24.0;
    let total_w = w_copy + w_close + 6.0;
    let x = card_rect.center_x() - total_w * 0.5;
    let y = card_rect.bottom + 8.0;
    (
        Rect::from_xywh(x, y, total_w, h),
        Rect::from_xywh(x, y, w_copy, h),
        Rect::from_xywh(x + total_w - w_close, y, w_close, h),
    )
}

pub fn get_shot_capsule_rects(selected_count: usize, width: f32) -> (Rect, Rect, Rect, Rect) {
    if selected_count == 0 {
        return (Rect::default(), Rect::default(), Rect::default(), Rect::default());
    }
    let h = 32.0;
    let w_copy = 120.0;
    let w_stitch = 86.0;
    let w_close = 28.0;
    let total_w = w_copy + w_stitch + w_close + 12.0;
    let x = (width - total_w) * 0.5;
    let y = 312.0;
    (
        Rect::from_xywh(x, y, total_w, h),
        Rect::from_xywh(x, y, w_copy, h),
        Rect::from_xywh(x + w_copy + 6.0, y, w_stitch, h),
        Rect::from_xywh(x + total_w - w_close, y, w_close, h),
    )
}

pub fn get_list_rect(card_rect: Rect) -> Rect {
    Rect::from_xywh(
        card_rect.left + 4.0,
        card_rect.top + HEADER_HEIGHT,
        card_rect.width() - 8.0,
        card_rect.height() - HEADER_HEIGHT - 6.0,
    )
}

pub fn get_row_rect(card: &CardItem, row_idx: usize, card_rect: Rect) -> Rect {
    let list_rect = get_list_rect(card_rect);
    let y = list_rect.top + (row_idx as f32) * ROW_HEIGHT - card.scroll_y;
    Rect::from_xywh(list_rect.left, y, list_rect.width(), ROW_HEIGHT)
}

pub fn hit_test_row(card: &CardItem, local_pt: Pt, card_rect: Rect) -> (Option<usize>, bool) {
    if !card.is_note() || card.snippets.is_empty() {
        return (None, false);
    }
    let list_rect = get_list_rect(card_rect);
    if !list_rect.contains(local_pt) {
        return (None, false);
    }
    let offset_y = (local_pt.y - list_rect.top) + card.scroll_y;
    if offset_y < 0.0 {
        return (None, false);
    }
    let row_idx = (offset_y / ROW_HEIGHT) as usize;
    if row_idx < card.snippets.len() {
        let row_rect = get_row_rect(card, row_idx, card_rect);
        let del_rect = Rect::from_xywh(row_rect.right - 22.0, row_rect.top + 3.0, 18.0, 18.0);
        if del_rect.contains(local_pt) {
            return (Some(row_idx), true);
        }
        return (Some(row_idx), false);
    }
    (None, false)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitPart {
    NewMemoBtn,
    ShotCapsuleCopy,
    ShotCapsuleStitch,
    ShotCapsuleClose,
    ShotCapsule,
    NoteCapsuleCopy,
    NoteCapsuleClose,
    NoteCapsule,
    NoteBtnSelect,
    NoteBtnAll,
    NoteBtnExit,
    MemoBtnPin,
    MemoBtnCopy,
    MemoCheckbox,
    ShotCheck,
    Cross,
    Card,
}

#[derive(Debug, Clone)]
pub struct HitResult {
    pub card_id: Option<String>,
    pub part: HitPart,
    pub row_idx: Option<usize>,
    pub is_row_del: bool,
}

pub fn hit_test(
    pt: Pt,
    cards: &[&CardItem],
    layouts: &[CardLayout],
    width: f32,
    selected_shot_count: usize,
) -> Option<HitResult> {
    let new_memo_rect = get_new_memo_btn_rect(width);
    if new_memo_rect.is_valid() && new_memo_rect.contains(pt) {
        return Some(HitResult {
            card_id: None,
            part: HitPart::NewMemoBtn,
            row_idx: None,
            is_row_del: false,
        });
    }

    let (tot_shot, copy_shot, stitch_shot, close_shot) = get_shot_capsule_rects(selected_shot_count, width);
    if tot_shot.is_valid() && tot_shot.contains(pt) {
        let part = if copy_shot.contains(pt) {
            HitPart::ShotCapsuleCopy
        } else if stitch_shot.contains(pt) {
            HitPart::ShotCapsuleStitch
        } else if close_shot.contains(pt) {
            HitPart::ShotCapsuleClose
        } else {
            HitPart::ShotCapsule
        };
        return Some(HitResult {
            card_id: None,
            part,
            row_idx: None,
            is_row_del: false,
        });
    }

    let has_any_selected = selected_shot_count > 0;
    for (it, layout) in cards.iter().zip(layouts.iter()).rev() {
        if it.falling {
            continue;
        }
        let Some(inv) = layout.transform.invert() else {
            continue;
        };
        let local_pt = inv.map(pt);

        if it.is_note() && !it.selected_snippet_ids.is_empty() {
            let (tot_nc, copy_nc, close_nc) = get_note_capsule_rects(it, layout.card_rect);
            if tot_nc.is_valid() && tot_nc.contains(local_pt) {
                let part = if copy_nc.contains(local_pt) {
                    HitPart::NoteCapsuleCopy
                } else if close_nc.contains(local_pt) {
                    HitPart::NoteCapsuleClose
                } else {
                    HitPart::NoteCapsule
                };
                return Some(HitResult {
                    card_id: Some(it.id.clone()),
                    part,
                    row_idx: None,
                    is_row_del: false,
                });
            }
        }

        if it.is_note() {
            let (btn1, btn2) = get_note_header_buttons(it, layout.card_rect);
            if btn1.is_valid() && btn1.contains(local_pt) {
                return Some(HitResult {
                    card_id: Some(it.id.clone()),
                    part: if it.multi_select_mode {
                        HitPart::NoteBtnAll
                    } else {
                        HitPart::NoteBtnSelect
                    },
                    row_idx: None,
                    is_row_del: false,
                });
            }
            if btn2.is_valid() && btn2.contains(local_pt) {
                return Some(HitResult {
                    card_id: Some(it.id.clone()),
                    part: HitPart::NoteBtnExit,
                    row_idx: None,
                    is_row_del: false,
                });
            }
        }

        if it.is_screenshot() {
            let chk_rect = get_shot_check_rect(layout.card_rect);
            if (it.hovered || it.selected || has_any_selected) && chk_rect.contains(local_pt) {
                return Some(HitResult {
                    card_id: Some(it.id.clone()),
                    part: HitPart::ShotCheck,
                    row_idx: None,
                    is_row_del: false,
                });
            }
        }

        if it.is_memo() {
            let (pin_rect, copy_rect, _) = get_memo_header_buttons(layout.card_rect);
            if pin_rect.contains(local_pt) {
                return Some(HitResult {
                    card_id: Some(it.id.clone()),
                    part: HitPart::MemoBtnPin,
                    row_idx: None,
                    is_row_del: false,
                });
            }
            if copy_rect.contains(local_pt) {
                return Some(HitResult {
                    card_id: Some(it.id.clone()),
                    part: HitPart::MemoBtnCopy,
                    row_idx: None,
                    is_row_del: false,
                });
            }
        }

        if layout.cross_rect.contains(local_pt) && (it.hovered || it.is_note() || it.is_memo()) {
            return Some(HitResult {
                card_id: Some(it.id.clone()),
                part: HitPart::Cross,
                row_idx: None,
                is_row_del: false,
            });
        }

        if layout.card_rect.contains(local_pt) {
            if it.is_note() {
                let (row_idx, is_del) = hit_test_row(it, local_pt, layout.card_rect);
                return Some(HitResult {
                    card_id: Some(it.id.clone()),
                    part: HitPart::Card,
                    row_idx,
                    is_row_del: is_del,
                });
            }
            if it.is_memo() {
                let chk_line = hit_test_memo_checkbox(it, local_pt, layout.card_rect);
                if let Some(line_idx) = chk_line {
                    return Some(HitResult {
                        card_id: Some(it.id.clone()),
                        part: HitPart::MemoCheckbox,
                        row_idx: Some(line_idx),
                        is_row_del: false,
                    });
                }
            }
            return Some(HitResult {
                card_id: Some(it.id.clone()),
                part: HitPart::Card,
                row_idx: None,
                is_row_del: false,
            });
        }

        let pin_rect = Rect::from_xywh(
            layout.anchor.x - PIN_WIDTH * 0.5,
            layout.card_rect.top - PIN_HEIGHT + PIN_OVERLAP,
            PIN_WIDTH,
            PIN_HEIGHT,
        );
        if pin_rect.contains(local_pt) {
            return Some(HitResult {
                card_id: Some(it.id.clone()),
                part: HitPart::Card,
                row_idx: None,
                is_row_del: false,
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::TextSnippet;

    #[test]
    fn mat2d_invert_roundtrip() {
        let t = Mat2D::translate(500.0, 30.0)
            .multiply(&Mat2D::rotate_deg(12.5))
            .multiply(&Mat2D::scale(1.035, 1.035))
            .multiply(&Mat2D::translate(-500.0, -30.0));
        let inv = t.invert().unwrap();
        let p = Pt::new(432.0, 128.0);
        let mapped = inv.map(t.map(p));
        assert!((mapped.x - p.x).abs() < 1e-3);
        assert!((mapped.y - p.y).abs() < 1e-3);
    }

    #[test]
    fn centering_and_capsule_hit_tests() {
        let mut line = LineState::default();
        line.hang_text("hello");
        line.note_card_1.tilt = 0.0;
        line.note_card_1.swing = 0.0;
        let cards = line.visible_cards();
        let layouts = compute_card_layouts(&cards, 1920.0, 0.0);
        assert!((layouts[0].anchor.x - 960.0).abs() < 0.1);

        let list_rect = get_list_rect(layouts[0].card_rect);
        let pt_row = Pt::new(list_rect.left + 40.0, list_rect.top + 10.0);
        let hit = hit_test(pt_row, &cards, &layouts, 1920.0, 0).unwrap();
        assert_eq!(hit.part, HitPart::Card);
        assert_eq!(hit.row_idx, Some(0));
        assert!(!hit.is_row_del);

        let (_, cp, st, cl) = get_shot_capsule_rects(2, 1920.0);
        assert_eq!(
            hit_test(Pt::new(cp.center_x(), cp.center_y()), &cards, &layouts, 1920.0, 2).unwrap().part,
            HitPart::ShotCapsuleCopy
        );
        assert_eq!(
            hit_test(Pt::new(st.center_x(), st.center_y()), &cards, &layouts, 1920.0, 2).unwrap().part,
            HitPart::ShotCapsuleStitch
        );
        assert_eq!(
            hit_test(Pt::new(cl.center_x(), cl.center_y()), &cards, &layouts, 1920.0, 2).unwrap().part,
            HitPart::ShotCapsuleClose
        );

        let _ = TextSnippet::new("x".into(), None, None);
    }

    #[test]
    fn memo_header_checkbox_and_new_btn_hit_tests() {
        let mut line = LineState::default();
        line.hang_text("clip text");
        let memo_id = line.add_memo("主题标题\n☐ 买咖啡\n☑ 回邮件".to_string(), 0);
        line.memos[0].tilt = 0.0;
        line.memos[0].swing = 0.0;
        line.note_card_1.tilt = 0.0;
        line.note_card_1.swing = 0.0;

        let cards = line.visible_cards();
        assert_eq!(cards.len(), 2);
        assert!(cards[0].is_memo());
        let layouts = compute_card_layouts(&cards, 1920.0, 0.0);

        let new_btn = get_new_memo_btn_rect(1920.0);
        assert_eq!(
            hit_test(Pt::new(new_btn.center_x(), new_btn.center_y()), &cards, &layouts, 1920.0, 0)
                .unwrap()
                .part,
            HitPart::NewMemoBtn
        );

        let (pin_r, copy_r, close_r) = get_memo_header_buttons(layouts[0].card_rect);
        let h_pin = hit_test(Pt::new(pin_r.center_x(), pin_r.center_y()), &cards, &layouts, 1920.0, 0).unwrap();
        assert_eq!(h_pin.part, HitPart::MemoBtnPin);
        assert_eq!(h_pin.card_id.as_deref(), Some(memo_id.as_str()));

        let h_copy = hit_test(Pt::new(copy_r.center_x(), copy_r.center_y()), &cards, &layouts, 1920.0, 0).unwrap();
        assert_eq!(h_copy.part, HitPart::MemoBtnCopy);

        let h_close = hit_test(Pt::new(close_r.center_x(), close_r.center_y()), &cards, &layouts, 1920.0, 0).unwrap();
        assert_eq!(h_close.part, HitPart::Cross);

        let body = get_memo_body_rect(layouts[0].card_rect);
        let chk_pt = Pt::new(body.left + 6.0, body.top + MEMO_ROW_HEIGHT * 1.5);
        let h_chk = hit_test(chk_pt, &cards, &layouts, 1920.0, 0).unwrap();
        assert_eq!(h_chk.part, HitPart::MemoCheckbox);
        assert_eq!(h_chk.row_idx, Some(1));
    }
}
