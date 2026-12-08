use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub const PHOTO_CARD_WIDTH: f32 = 150.0;
pub const NOTE_CARD_WIDTH: f32 = 180.0;
pub const NOTE_CARD_HEIGHT: f32 = 144.0;
pub const MEMO_CARD_WIDTH: f32 = 176.0;
pub const MEMO_ROW_HEIGHT: f32 = 20.0;
pub const ROW_HEIGHT: f32 = 22.0;
pub const HEADER_HEIGHT: f32 = 24.0;

pub const MAX_PHOTO_W: f32 = PHOTO_CARD_WIDTH - 14.0; // 136.0
pub const MAX_PHOTO_H: f32 = 104.0;
pub const FRAME_RADIUS: f32 = 16.0;
pub const FRAME_INSET: f32 = 4.0;
pub const PIN_WIDTH: f32 = 9.0;
pub const PIN_HEIGHT: f32 = 26.0;
pub const PIN_ABOVE: f32 = 9.5;
pub const PIN_OVERLAP: f32 = 12.0;

#[derive(Debug, Clone, Copy)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct NotePalette {
    #[allow(dead_code)]
    pub name: &'static str,
    pub bg_top: Rgba,
    pub bg_bot: Rgba,
    pub border: Rgba,
    pub text: Rgba,
    pub subtext: Rgba,
    pub fold: Rgba,
    pub highlight: Rgba,
}

pub const PASTEL_PALETTES: [NotePalette; 2] = [
    NotePalette {
        name: "Canary Yellow",
        bg_top: Rgba::rgb(255, 253, 235),
        bg_bot: Rgba::rgb(255, 244, 200),
        border: Rgba::rgb(240, 222, 168),
        text: Rgba::rgb(68, 56, 42),
        subtext: Rgba::rgb(145, 128, 105),
        fold: Rgba::rgb(242, 226, 175),
        highlight: Rgba::new(0, 0, 0, 14),
    },
    NotePalette {
        name: "Sky Blue",
        bg_top: Rgba::rgb(244, 249, 255),
        bg_bot: Rgba::rgb(226, 240, 255),
        border: Rgba::rgb(198, 222, 252),
        text: Rgba::rgb(38, 55, 80),
        subtext: Rgba::rgb(105, 128, 160),
        fold: Rgba::rgb(205, 226, 250),
        highlight: Rgba::new(0, 0, 0, 14),
    },
];

pub fn now_unix_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

static RNG_SEED: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);

pub fn next_rand_u64() -> u64 {
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1);
    let prev = RNG_SEED.fetch_add(0x9E37_79B9_7F4A_7C15 ^ t.rotate_left(13), Ordering::Relaxed);
    let mut x = prev ^ t;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    x
}

pub fn rand_range_f32(min: f32, max: f32) -> f32 {
    let unit = ((next_rand_u64() >> 11) as f64) / ((1u64 << 53) as f64);
    min + (max - min) * (unit as f32)
}

pub fn new_uuid_v4() -> String {
    let a = next_rand_u64();
    let b = next_rand_u64();
    let bytes: [u8; 16] = [
        (a >> 56) as u8,
        (a >> 48) as u8,
        (a >> 40) as u8,
        (a >> 32) as u8,
        (a >> 24) as u8,
        (a >> 16) as u8,
        (((a >> 8) as u8) & 0x0f) | 0x40,
        a as u8,
        ((b >> 56) as u8 & 0x3f) | 0x80,
        (b >> 48) as u8,
        (b >> 40) as u8,
        (b >> 32) as u8,
        (b >> 24) as u8,
        (b >> 16) as u8,
        (b >> 8) as u8,
        b as u8,
    ];
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3],
        bytes[4], bytes[5], bytes[6], bytes[7],
        bytes[8], bytes[9], bytes[10], bytes[11],
        bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

pub fn calculate_photo_size(orig_w: f32, orig_h: f32) -> (f32, f32) {
    if orig_w <= 0.0 || orig_h <= 0.0 {
        return (MAX_PHOTO_W, MAX_PHOTO_H);
    }
    let scale = (MAX_PHOTO_W / orig_w).min(MAX_PHOTO_H / orig_h);
    (orig_w * scale, orig_h * scale)
}

pub fn calculate_card_size(photo_w: f32, photo_h: f32) -> (f32, f32) {
    (photo_w + FRAME_INSET * 2.0, photo_h + FRAME_INSET * 2.0)
}

#[derive(Debug, Clone)]
pub struct ThumbBitmap {
    pub width: u32,
    pub height: u32,
    /// Premultiplied BGRA bytes (4 * width * height)
    pub bgra: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct TextSnippet {
    pub id: String,
    pub text: String,
    pub time: f64,
    pub last_used_time: f64,
    pub is_url: bool,
}

impl TextSnippet {
    pub fn new(text: String, timestamp: Option<f64>, snippet_id: Option<String>) -> Self {
        let trimmed = text.trim();
        let lower = trimmed.get(..8).unwrap_or(trimmed).to_ascii_lowercase();
        let is_url = lower.starts_with("http://") || lower.starts_with("https://");
        let ts = timestamp.unwrap_or_else(now_unix_secs);
        Self {
            id: snippet_id.unwrap_or_else(new_uuid_v4),
            text,
            time: ts,
            last_used_time: ts,
            is_url,
        }
    }

    pub fn with_last_used(mut self, last_used: Option<f64>) -> Self {
        self.last_used_time = last_used.unwrap_or(self.time);
        self
    }

    pub fn time_ago_str(&self, now: f64) -> String {
        let diff = (now - self.last_used_time).max(0.0);
        if diff < 60.0 {
            "刚刚".to_string()
        } else if diff < 3600.0 {
            format!("{}m", (diff / 60.0) as u64)
        } else if diff < 86400.0 {
            format!("{}h", (diff / 3600.0) as u64)
        } else {
            format!("{}d", (diff / 86400.0) as u64)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardKind {
    Screenshot,
    Note,
    Memo,
}

#[derive(Debug, Clone)]
pub struct CardItem {
    pub id: String,
    pub kind: CardKind,
    pub path: Option<PathBuf>,
    #[allow(dead_code)]
    pub created_time: f64,
    pub last_used_time: f64,

    // Tilt & Physics
    pub tilt: f32,
    pub swing: f32,
    pub swing_velocity: f32,

    // Falling
    pub falling: bool,
    pub fall_progress: f32,
    pub fall_duration: f32,

    // Interaction
    pub dragging: bool,
    pub hovered: bool,
    pub pressed: bool,
    pub press_start_time: f64,
    pub press_scale: f32,
    pub anchor_x: Option<f32>,

    // Feedback
    pub copied_time: f64,

    // Note card state
    pub card_index: usize,
    pub snippets: Vec<TextSnippet>,
    pub scroll_y: f32,
    pub target_scroll_y: f32,
    pub hovered_row_idx: Option<usize>,
    pub hovered_del_row: Option<usize>,
    pub copied_row_idx: Option<usize>,
    pub copied_row_time: f64,

    // Memo card state
    pub memo_content: String,
    pub memo_color_idx: u8,
    pub memo_pinned: bool,
    pub memo_topmost: bool,
    pub memo_desktop_rect: Option<crate::memo::DesktopRect>,
    pub memo_updated_time: f64,
    pub hovered_memo_check_line: Option<usize>,

    // Multi-select
    pub selected: bool,
    pub selected_snippet_ids: HashSet<String>,
    pub multi_select_mode: bool,
    pub last_selected_row_idx: Option<usize>,

    // Dimensions & thumbnail
    pub card_w: f32,
    pub card_h: f32,
    pub photo_w: f32,
    pub photo_h: f32,
    pub thumb: Option<ThumbBitmap>,
    pub thumb_gen: u64,
}

impl CardItem {
    pub fn new_note(card_index: usize) -> Self {
        let now = now_unix_secs();
        Self {
            id: new_uuid_v4(),
            kind: CardKind::Note,
            path: None,
            created_time: now,
            last_used_time: now,
            tilt: rand_range_f32(-2.2, 2.2),
            swing: 16.0,
            swing_velocity: 0.0,
            falling: false,
            fall_progress: 0.0,
            fall_duration: 0.55,
            dragging: false,
            hovered: false,
            pressed: false,
            press_start_time: 0.0,
            press_scale: 1.0,
            anchor_x: None,
            copied_time: 0.0,
            card_index,
            snippets: Vec::new(),
            scroll_y: 0.0,
            target_scroll_y: 0.0,
            hovered_row_idx: None,
            hovered_del_row: None,
            copied_row_idx: None,
            copied_row_time: 0.0,
            memo_content: String::new(),
            memo_color_idx: 0,
            memo_pinned: false,
            memo_topmost: true,
            memo_desktop_rect: None,
            memo_updated_time: now,
            hovered_memo_check_line: None,
            selected: false,
            selected_snippet_ids: HashSet::new(),
            multi_select_mode: false,
            last_selected_row_idx: None,
            card_w: NOTE_CARD_WIDTH,
            card_h: NOTE_CARD_HEIGHT,
            photo_w: 0.0,
            photo_h: 0.0,
            thumb: None,
            thumb_gen: 0,
        }
    }

    pub fn new_screenshot(path: PathBuf, thumb: ThumbBitmap, photo_w: f32, photo_h: f32) -> Self {
        let (card_w, card_h) = calculate_card_size(photo_w, photo_h);
        let now = now_unix_secs();
        Self {
            id: new_uuid_v4(),
            kind: CardKind::Screenshot,
            path: Some(path),
            created_time: now,
            last_used_time: now,
            tilt: rand_range_f32(-2.2, 2.2),
            swing: 16.0,
            swing_velocity: 0.0,
            falling: false,
            fall_progress: 0.0,
            fall_duration: 0.55,
            dragging: false,
            hovered: false,
            pressed: false,
            press_start_time: 0.0,
            press_scale: 1.0,
            anchor_x: None,
            copied_time: 0.0,
            card_index: 0,
            snippets: Vec::new(),
            scroll_y: 0.0,
            target_scroll_y: 0.0,
            hovered_row_idx: None,
            hovered_del_row: None,
            copied_row_idx: None,
            copied_row_time: 0.0,
            memo_content: String::new(),
            memo_color_idx: 0,
            memo_pinned: false,
            memo_topmost: true,
            memo_desktop_rect: None,
            memo_updated_time: now,
            hovered_memo_check_line: None,
            selected: false,
            selected_snippet_ids: HashSet::new(),
            multi_select_mode: false,
            last_selected_row_idx: None,
            card_w,
            card_h,
            photo_w,
            photo_h,
            thumb: Some(thumb),
            thumb_gen: 1,
        }
    }

    pub fn with_last_used_time(mut self, ts: f64) -> Self {
        self.last_used_time = ts;
        self
    }

    pub fn from_memo_record(rec: &crate::memo::MemoRecord) -> Self {
        let card_h = crate::memo::card_height_for_memo(&rec.content);
        Self {
            id: rec.id.clone(),
            kind: CardKind::Memo,
            path: None,
            created_time: rec.created_time,
            last_used_time: rec.updated_time,
            tilt: rand_range_f32(-1.8, 1.8),
            swing: 8.0,
            swing_velocity: 0.0,
            falling: false,
            fall_progress: 0.0,
            fall_duration: 0.55,
            dragging: false,
            hovered: false,
            pressed: false,
            press_start_time: 0.0,
            press_scale: 1.0,
            anchor_x: None,
            copied_time: 0.0,
            card_index: 0,
            snippets: Vec::new(),
            scroll_y: 0.0,
            target_scroll_y: 0.0,
            hovered_row_idx: None,
            hovered_del_row: None,
            copied_row_idx: None,
            copied_row_time: 0.0,
            memo_content: rec.content.clone(),
            memo_color_idx: rec.color_idx % 4,
            memo_pinned: rec.pinned_desktop,
            memo_topmost: rec.desktop_topmost,
            memo_desktop_rect: rec.desktop_rect,
            memo_updated_time: rec.updated_time,
            hovered_memo_check_line: None,
            selected: false,
            selected_snippet_ids: HashSet::new(),
            multi_select_mode: false,
            last_selected_row_idx: None,
            card_w: MEMO_CARD_WIDTH,
            card_h,
            photo_w: 0.0,
            photo_h: 0.0,
            thumb: None,
            thumb_gen: 0,
        }
    }

    pub fn new_memo(content: String, color_idx: u8) -> Self {
        let rec = crate::memo::MemoRecord::new(content, color_idx);
        let mut c = Self::from_memo_record(&rec);
        c.swing = 14.0;
        c
    }

    pub fn to_memo_record(&self) -> crate::memo::MemoRecord {
        crate::memo::MemoRecord {
            id: self.id.clone(),
            content: self.memo_content.clone(),
            color_idx: self.memo_color_idx % 4,
            created_time: self.created_time,
            updated_time: self.memo_updated_time,
            pinned_desktop: self.memo_pinned,
            desktop_topmost: self.memo_topmost,
            desktop_rect: self.memo_desktop_rect,
        }
    }

    pub fn update_memo_content(&mut self, content: String) {
        self.memo_content = content;
        self.memo_updated_time = now_unix_secs();
        self.last_used_time = self.memo_updated_time;
        self.card_h = crate::memo::card_height_for_memo(&self.memo_content);
    }

    pub fn set_thumbnail(&mut self, thumb: ThumbBitmap, photo_w: f32, photo_h: f32) {
        self.photo_w = photo_w;
        self.photo_h = photo_h;
        let (cw, ch) = calculate_card_size(photo_w, photo_h);
        self.card_w = cw;
        self.card_h = ch;
        self.thumb = Some(thumb);
        self.thumb_gen = self.thumb_gen.wrapping_add(1);
    }

    pub fn is_note(&self) -> bool {
        self.kind == CardKind::Note
    }

    pub fn is_memo(&self) -> bool {
        self.kind == CardKind::Memo
    }

    pub fn is_screenshot(&self) -> bool {
        self.kind == CardKind::Screenshot
    }

    pub fn palette(&self) -> &'static NotePalette {
        &PASTEL_PALETTES[self.card_index % PASTEL_PALETTES.len()]
    }

    pub fn set_snippets(&mut self, snippets: Vec<TextSnippet>) {
        self.snippets = snippets;
        self.update_note_dimensions();
    }

    pub fn update_note_dimensions(&mut self) {
        if self.is_note() {
            let count = self.snippets.len();
            if count <= 5 {
                self.card_h = NOTE_CARD_HEIGHT;
            } else {
                self.card_h = NOTE_CARD_HEIGHT + (count - 5) as f32 * ROW_HEIGHT;
            }
            self.clamp_scroll();
        }
    }

    pub fn max_scroll_y(&self) -> f32 {
        let total_h = self.snippets.len() as f32 * ROW_HEIGHT;
        let visible_h = self.card_h - HEADER_HEIGHT - 6.0;
        (total_h - visible_h).max(0.0)
    }

    pub fn scroll_by(&mut self, delta_pixels: f32) {
        let max_s = self.max_scroll_y();
        self.target_scroll_y = (self.target_scroll_y - delta_pixels).clamp(0.0, max_s);
    }

    pub fn clamp_scroll(&mut self) {
        let max_s = self.max_scroll_y();
        self.target_scroll_y = self.target_scroll_y.clamp(0.0, max_s);
        self.scroll_y = self.scroll_y.clamp(0.0, max_s);
    }

    pub fn toggle_select_snippet(&mut self, snip_id: &str) {
        if self.selected_snippet_ids.contains(snip_id) {
            self.selected_snippet_ids.remove(snip_id);
        } else {
            self.selected_snippet_ids.insert(snip_id.to_string());
        }
    }

    pub fn select_all_snippets(&mut self) {
        self.selected_snippet_ids = self.snippets.iter().map(|s| s.id.clone()).collect();
    }

    pub fn clear_snippet_selection(&mut self) {
        self.selected_snippet_ids.clear();
        self.multi_select_mode = false;
        self.last_selected_row_idx = None;
    }

    pub fn select_range_snippets(&mut self, from_idx: usize, to_idx: usize) {
        if self.snippets.is_empty() {
            return;
        }
        let low = from_idx.min(to_idx);
        let high = from_idx.max(to_idx).min(self.snippets.len() - 1);
        for i in low..=high {
            self.selected_snippet_ids.insert(self.snippets[i].id.clone());
        }
    }

    pub fn nudge(&mut self, degrees: f32) {
        if !self.falling && !self.dragging {
            self.swing += degrees;
        }
    }

    pub fn update_physics(&mut self, dt: f32, now: f64) -> bool {
        let mut active = false;

        if !self.falling {
            if self.swing.abs() > 0.01 || self.swing_velocity.abs() > 0.01 {
                active = true;
                let stiffness = 42.0_f32;
                let damping = 3.2_f32;
                let accel = -stiffness * self.swing - damping * self.swing_velocity;
                self.swing_velocity += accel * dt;
                self.swing += self.swing_velocity * dt;
                if self.swing.abs() < 0.01 && self.swing_velocity.abs() < 0.01 {
                    self.swing = 0.0;
                    self.swing_velocity = 0.0;
                }
            }
        } else {
            active = true;
            self.fall_progress += dt / self.fall_duration;
            if self.fall_progress >= 1.0 {
                self.fall_progress = 1.0;
            }
        }

        if self.pressed {
            let hold_duration = ((now - self.press_start_time).max(0.0)) as f32;
            let target_scale = (1.0 - (hold_duration / 0.45) * 0.05).max(0.95);
            if (self.press_scale - target_scale).abs() > 0.005 {
                self.press_scale += (target_scale - self.press_scale) * (dt * 10.0).min(1.0);
                active = true;
            } else {
                self.press_scale = target_scale;
            }
        } else if (self.press_scale - 1.0).abs() > 0.005 {
            self.press_scale += (1.0 - self.press_scale) * (dt * 15.0).min(1.0);
            active = true;
        } else {
            self.press_scale = 1.0;
        }

        if self.is_note() {
            let diff_y = self.target_scroll_y - self.scroll_y;
            if diff_y.abs() > 0.3 {
                self.scroll_y += diff_y * (dt * 16.0).min(1.0);
                active = true;
            } else {
                self.scroll_y = self.target_scroll_y;
            }
        }

        if self.is_copied(now) || self.is_row_copied(now) {
            active = true;
        }

        active
    }

    pub fn is_copied(&self, now: f64) -> bool {
        self.copied_time > 0.0 && (now - self.copied_time) < 1.2
    }

    pub fn is_row_copied(&self, now: f64) -> bool {
        self.copied_row_time > 0.0 && (now - self.copied_row_time) < 1.2
    }

    pub fn copied_alpha(&self, now: f64) -> f32 {
        if self.copied_time <= 0.0 {
            return 0.0;
        }
        let elapsed = (now - self.copied_time) as f32;
        if elapsed >= 1.2 {
            0.0
        } else if elapsed < 0.8 {
            1.0
        } else {
            (1.0 - (elapsed - 0.8) / 0.4).max(0.0)
        }
    }

    pub fn copied_row_alpha(&self, now: f64) -> f32 {
        if self.copied_row_time <= 0.0 {
            return 0.0;
        }
        let elapsed = (now - self.copied_row_time) as f32;
        if elapsed >= 1.2 {
            0.0
        } else if elapsed < 0.8 {
            1.0
        } else {
            (1.0 - (elapsed - 0.8) / 0.4).max(0.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamic_note_height_and_url_detection() {
        let mut card = CardItem::new_note(0);
        assert_eq!(card.card_h, 144.0);

        let snips: Vec<TextSnippet> = (0..10)
            .map(|i| TextSnippet::new(format!("https://example.com/{i}"), Some(1000.0), None))
            .collect();
        assert!(snips[0].is_url);
        card.set_snippets(snips);
        assert_eq!(card.card_h, 254.0);
        assert_eq!(card.max_scroll_y(), 0.0);

        let plain = TextSnippet::new("plain text".into(), Some(1000.0), None);
        assert!(!plain.is_url);
    }

    #[test]
    fn physics_converges_and_stops() {
        let mut card = CardItem::new_note(0);
        let now = now_unix_secs();
        for _ in 0..400 {
            card.update_physics(0.016, now + 5.0);
        }
        assert!(!card.update_physics(0.016, now + 5.0));
        assert_eq!(card.swing, 0.0);
    }

    #[test]
    fn time_ago_reflects_last_used_after_copy_renewal() {
        let now = 2_000_000_000.0;
        let created = now - 42.0 * 3600.0;
        let mut snip = TextSnippet::new("hello".into(), Some(created), None);
        assert_eq!(snip.time_ago_str(now), "1d");

        snip.last_used_time = now;
        assert_eq!(snip.time_ago_str(now), "刚刚");
        assert!((snip.time - created).abs() < 1e-6);
    }
}
