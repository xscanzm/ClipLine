use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::i18n::format_time_ago;
use crate::storage::{DesktopRect, MemoRecord};

pub const PHOTO_CARD_WIDTH: f32 = 150.0;
pub const NOTE_CARD_WIDTH: f32 = 186.0;
pub const NOTE_CARD_HEIGHT: f32 = 144.0;
pub const MEMO_CARD_WIDTH: f32 = 178.0;
pub const MEMO_ROW_HEIGHT: f32 = 20.0;
pub const ROW_HEIGHT: f32 = 22.0;
pub const HEADER_HEIGHT: f32 = 24.0;
pub const MAX_PHOTO_W: f32 = PHOTO_CARD_WIDTH - 14.0;
pub const MAX_PHOTO_H: f32 = 104.0;
pub const MIN_SHOT_CARD_W: f32 = 96.0;
pub const MIN_SHOT_CARD_H: f32 = 56.0;
pub const THUMB_SUPERSAMPLE: f32 = 2.0;
pub const FRAME_RADIUS: f32 = 16.0;
pub const FRAME_INSET: f32 = 4.0;
pub const PIN_WIDTH: f32 = 9.0;
pub const PIN_HEIGHT: f32 = 26.0;
pub const PIN_ABOVE: f32 = 9.5;
pub const PIN_OVERLAP: f32 = 12.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba { pub r: u8, pub g: u8, pub b: u8, pub a: u8 }
impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self { Self { r, g, b, a } }
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self { Self { r, g, b, a: 255 } }
    pub const fn hex(v: u32) -> Self { Self { r: (v >> 16) as u8, g: (v >> 8) as u8, b: v as u8, a: 255 } }
    pub const fn hexa(v: u32) -> Self { Self { r: (v >> 24) as u8, g: (v >> 16) as u8, b: (v >> 8) as u8, a: v as u8 } }
    pub const fn with_alpha(self, a: u8) -> Self { Self { r: self.r, g: self.g, b: self.b, a } }
}

#[derive(Debug, Clone, Copy)]
pub struct PaperPalette {
    pub bg_top: Rgba, pub bg_bot: Rgba, pub header: Rgba, pub border: Rgba, pub fold: Rgba,
    pub text: Rgba, pub subtext: Rgba, pub accent: Rgba, pub highlight: Rgba,
}
impl PaperPalette {
    const fn from_hex(c: [u32; 8], hi: u32) -> Self {
        Self {
            bg_top: Rgba::hex(c[0]), bg_bot: Rgba::hex(c[1]), header: Rgba::hex(c[2]), border: Rgba::hex(c[3]),
            fold: Rgba::hex(c[4]), text: Rgba::hex(c[5]), subtext: Rgba::hex(c[6]), accent: Rgba::hex(c[7]), highlight: Rgba::hexa(hi),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct UiTheme {
    pub dark: bool,
    pub rope_shadow: Rgba, pub rope_main: Rgba, pub rope_spec: Rgba,
    pub capsule_bg: Rgba, pub capsule_bg_hover: Rgba, pub capsule_border: Rgba, pub capsule_border_hover: Rgba,
    pub capsule_text: Rgba, pub capsule_subtext: Rgba, pub capsule_accent: Rgba, pub capsule_accent_bg: Rgba,
    pub hint_bg: Rgba, pub hint_border: Rgba, pub hint_text: Rgba,
    pub frame_top: Rgba, pub frame_bot: Rgba, pub frame_border_top: Rgba, pub frame_border_mid: Rgba, pub frame_border_bot: Rgba,
    pub url_text: Rgba, pub copied_fg: Rgba, pub copied_bg: Rgba,
}

pub const LIGHT_THEME: UiTheme = UiTheme {
    dark: false,
    rope_shadow: Rgba::hexa(0x00000032), rope_main: Rgba::hexa(0x8C8E94DC), rope_spec: Rgba::hexa(0xFFFFFF6E),
    capsule_bg: Rgba::hexa(0xFFFFFFFA), capsule_bg_hover: Rgba::hexa(0xF8FBFFFE),
    capsule_border: Rgba::hexa(0x0F172A1A), capsule_border_hover: Rgba::hexa(0x3B82F678),
    capsule_text: Rgba::hex(0x1E293B), capsule_subtext: Rgba::hex(0x64748B),
    capsule_accent: Rgba::hex(0x2563EB), capsule_accent_bg: Rgba::hexa(0x3B82F61A),
    hint_bg: Rgba::hexa(0xFFFFFFBE), hint_border: Rgba::hexa(0xFFFFFFDC), hint_text: Rgba::hexa(0x475569E6),
    frame_top: Rgba::hexa(0xFFFFFFEE), frame_bot: Rgba::hexa(0xF4F8FCDA),
    frame_border_top: Rgba::hexa(0xFFFFFFF0), frame_border_mid: Rgba::hexa(0xFFFFFF7D), frame_border_bot: Rgba::hexa(0xCDD7E696),
    url_text: Rgba::hex(0x1E5AB9), copied_fg: Rgba::hex(0x16823A), copied_bg: Rgba::hexa(0x22C55E22),
};

pub const DARK_THEME: UiTheme = UiTheme {
    dark: true,
    rope_shadow: Rgba::hexa(0x00000078), rope_main: Rgba::hexa(0xB9C0CECD), rope_spec: Rgba::hexa(0xFFFFFF5A),
    capsule_bg: Rgba::hexa(0x1C222EF4), capsule_bg_hover: Rgba::hexa(0x242C3AFC),
    capsule_border: Rgba::hexa(0xFFFFFF22), capsule_border_hover: Rgba::hexa(0x60A5FA96),
    capsule_text: Rgba::hex(0xF1F5F9), capsule_subtext: Rgba::hex(0x94A3B8),
    capsule_accent: Rgba::hex(0x60A5FA), capsule_accent_bg: Rgba::hexa(0x3B82F62E),
    hint_bg: Rgba::hexa(0x1C222ED8), hint_border: Rgba::hexa(0xFFFFFF24), hint_text: Rgba::hex(0xE2E8F0),
    frame_top: Rgba::hexa(0x2A3140F2), frame_bot: Rgba::hexa(0x1C212CE8),
    frame_border_top: Rgba::hexa(0xFFFFFF46), frame_border_mid: Rgba::hexa(0xFFFFFF1C), frame_border_bot: Rgba::hexa(0x0000005A),
    url_text: Rgba::hex(0x7DB9FF), copied_fg: Rgba::hex(0x4ADE80), copied_bg: Rgba::hexa(0x22C55E2C),
};

impl UiTheme {
    pub const fn for_dark(dark: bool) -> &'static Self { if dark { &DARK_THEME } else { &LIGHT_THEME } }
}

const CLIP_LIGHT: [PaperPalette; 2] = [
    PaperPalette::from_hex([0xFFFDEB, 0xFFF4C8, 0xFCF4D2, 0xF0DEA8, 0xF2E2AF, 0x44382A, 0x8C7A64, 0xB4782A], 0x0000000E),
    PaperPalette::from_hex([0xF4F9FF, 0xE2F0FF, 0xE0EDFE, 0xC6DEFC, 0xCDE2FA, 0x263750, 0x647C9C, 0x306CC8], 0x0000000E),
];
const CLIP_DARK: [PaperPalette; 2] = [
    PaperPalette::from_hex([0x342E21, 0x29241A, 0x3C3526, 0x605438, 0x483F2C, 0xF8F1E0, 0xB8AA8A, 0xF5BE52], 0xFFFFFF12),
    PaperPalette::from_hex([0x222E40, 0x1A2433, 0x28364A, 0x445C7E, 0x32445E, 0xE8F2FF, 0x9AB0CE, 0x60A5FA], 0xFFFFFF12),
];
const MEMO_LIGHT: [PaperPalette; 4] = [
    PaperPalette::from_hex([0xFDFAF5, 0xF7F1E8, 0xF2EADD, 0xDED3C3, 0xECE2D2, 0x2A2E36, 0x7E8490, 0x9E7446], 0x0000000E),
    PaperPalette::from_hex([0xF1FCF6, 0xE2F6EC, 0xD7F1E4, 0xB8E0CB, 0xCAEBD9, 0x24342C, 0x668274, 0x228654], 0x0000000E),
    PaperPalette::from_hex([0xFEF4F6, 0xFCE7EC, 0xF9DDE4, 0xECC4CF, 0xF4D2DC, 0x38262C, 0x8A6C76, 0xBE4A6C], 0x0000000E),
    PaperPalette::from_hex([0xF7F4FE, 0xEDE7FC, 0xE5DDF9, 0xCEC2EE, 0xDBD1F5, 0x2C263C, 0x766E90, 0x704EBE], 0x0000000E),
];
const MEMO_DARK: [PaperPalette; 4] = [
    PaperPalette::from_hex([0x2E2A26, 0x25221E, 0x36312C, 0x564E44, 0x403A34, 0xF4EEE6, 0xACA498, 0xD6A670], 0xFFFFFF12),
    PaperPalette::from_hex([0x1F3028, 0x182720, 0x253930, 0x3E6050, 0x2E473B, 0xE6F8EE, 0x94B6A4, 0x4AC888], 0xFFFFFF12),
    PaperPalette::from_hex([0x34242A, 0x2A1C22, 0x3D2A31, 0x62424E, 0x49323B, 0xFCEAF0, 0xBE9AA6, 0xF47298], 0xFFFFFF12),
    PaperPalette::from_hex([0x2A2638, 0x211E2D, 0x322D42, 0x524A6E, 0x3D3752, 0xF0ECFE, 0xAAA2C6, 0xA78BFA], 0xFFFFFF12),
];

pub fn memo_palette(idx: u8, dark: bool) -> &'static PaperPalette { &(if dark { &MEMO_DARK } else { &MEMO_LIGHT })[(idx as usize) % 4] }
pub fn clip_palette(page: usize, dark: bool) -> &'static PaperPalette { &(if dark { &CLIP_DARK } else { &CLIP_LIGHT })[page % 2] }

pub fn now_unix_secs() -> f64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0) }
static RNG_SEED: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);

pub fn next_rand_u64() -> u64 {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
    let mut x = RNG_SEED.fetch_add(0x9E37_79B9_7F4A_7C15 ^ t.rotate_left(13), Ordering::Relaxed) ^ t;
    x ^= x << 13; x ^= x >> 7; x ^ (x << 17)
}
pub fn rand_range_f32(min: f32, max: f32) -> f32 { min + (max - min) * (((next_rand_u64() >> 11) as f64 / (1u64 << 53) as f64) as f32) }

pub fn new_uuid_v4() -> String {
    let (a, b) = (next_rand_u64(), next_rand_u64());
    let mut u = [0u8; 16];
    u[..8].copy_from_slice(&a.to_be_bytes());
    u[8..].copy_from_slice(&b.to_be_bytes());
    (u[6], u[8]) = (((a >> 8) as u8 & 0x0f) | 0x40, ((b >> 56) as u8 & 0x3f) | 0x80);
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        u[0], u[1], u[2], u[3], u[4], u[5], u[6], u[7], u[8], u[9], u[10], u[11], u[12], u[13], u[14], u[15]
    )
}

pub fn calculate_photo_size(ow: f32, oh: f32) -> (f32, f32) {
    if ow <= 0.0 || oh <= 0.0 { return (MAX_PHOTO_W, MAX_PHOTO_H); }
    let s = (MAX_PHOTO_W / ow).min(MAX_PHOTO_H / oh);
    (ow * s, oh * s)
}
pub fn calculate_card_size(pw: f32, ph: f32) -> (f32, f32) {
    ((pw + FRAME_INSET * 2.0).max(MIN_SHOT_CARD_W), (ph + FRAME_INSET * 2.0).max(MIN_SHOT_CARD_H))
}
pub fn fade_alpha(since: f64, now: f64) -> f32 {
    if since <= 0.0 { return 0.0; }
    let e = (now - since) as f32;
    if e >= 1.2 { 0.0 } else if e < 0.8 { 1.0 } else { (1.0 - (e - 0.8) / 0.4).max(0.0) }
}

pub fn parse_color_token(text: &str) -> Option<Rgba> {
    let s = text.trim();
    if let Some(hex) = s.strip_prefix('#').filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit())) {
        if hex.len() == 6 { return Some(Rgba::hex(u32::from_str_radix(hex, 16).ok()?)); }
        if hex.len() == 3 {
            let d = |i: usize| u8::from_str_radix(&hex[i..i + 1], 16).ok().map(|n| n * 17);
            return Some(Rgba::rgb(d(0)?, d(1)?, d(2)?));
        }
    }
    let lower = s.to_ascii_lowercase();
    let mut it = lower.strip_prefix("rgb(")?.strip_suffix(')')?.split(',').map(|p| p.trim().parse::<u8>().ok());
    let (r, g, b, extra) = (it.next()??, it.next()??, it.next()??, it.next());
    extra.is_none().then_some(Rgba::rgb(r, g, b))
}

#[derive(Debug, Clone, PartialEq, Eq)] pub enum MemoLineKind { Plain, Todo { checked: bool } }
#[derive(Debug, Clone, PartialEq, Eq)] pub struct ParsedMemoLine { pub line_idx: usize, pub kind: MemoLineKind, pub text: String }
#[derive(Debug, Clone, Copy, PartialEq, Eq)] enum TodoStyle { Box, MarkdownDash, MarkdownBracket }

fn split_leading_ws(line: &str) -> (&str, &str) {
    let t = line.trim_start_matches([' ', '\t']);
    (&line[..line.len() - t.len()], t)
}

fn match_todo_prefix(trimmed: &str) -> Option<(usize, bool, TodoStyle)> {
    const RULES: &[(&str, bool, TodoStyle)] = &[
        ("☐ ", false, TodoStyle::Box), ("☐", false, TodoStyle::Box),
        ("☑ ", true, TodoStyle::Box), ("☑", true, TodoStyle::Box),
        ("- [ ] ", false, TodoStyle::MarkdownDash), ("- [x] ", true, TodoStyle::MarkdownDash),
        ("- [X] ", true, TodoStyle::MarkdownDash), ("[ ] ", false, TodoStyle::MarkdownBracket),
        ("[x] ", true, TodoStyle::MarkdownBracket), ("[X] ", true, TodoStyle::MarkdownBracket),
    ];
    RULES.iter().find(|&&(p, _, _)| trimmed.starts_with(p)).map(|&(p, c, s)| (p.len(), c, s))
}

pub fn parse_memo_lines(content: &str) -> Vec<ParsedMemoLine> {
    if content.is_empty() { return Vec::new(); }
    content.split('\n').enumerate().map(|(line_idx, raw)| {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let (_, trimmed) = split_leading_ws(line);
        match match_todo_prefix(trimmed) {
            Some((plen, checked, _)) => ParsedMemoLine { line_idx, kind: MemoLineKind::Todo { checked }, text: trimmed[plen..].trim_end().to_string() },
            None => ParsedMemoLine { line_idx, kind: MemoLineKind::Plain, text: line.trim().to_string() },
        }
    }).collect()
}

pub fn memo_todo_progress(lines: &[ParsedMemoLine]) -> (usize, usize) {
    lines.iter().fold((0, 0), |(d, t), l| if let MemoLineKind::Todo { checked } = l.kind { (d + usize::from(checked), t + 1) } else { (d, t) })
}

pub fn checklist_prefix_utf16_len(line: &str) -> Option<(usize, bool)> {
    let (lead, trimmed) = split_leading_ws(line.strip_suffix('\r').unwrap_or(line));
    let (plen, checked, _) = match_todo_prefix(trimmed)?;
    Some((lead.encode_utf16().count() + trimmed[..plen].encode_utf16().count(), checked))
}

pub fn toggle_single_checklist_line(line: &str) -> Option<String> {
    let (lead, trimmed) = split_leading_ws(line.strip_suffix('\r').unwrap_or(line));
    let (plen, checked, style) = match_todo_prefix(trimmed)?;
    let prefix = match (style, checked) {
        (TodoStyle::Box, false) => "☑ ", (TodoStyle::Box, true) => "☐ ",
        (TodoStyle::MarkdownDash, false) => "- [x] ", (TodoStyle::MarkdownDash, true) => "- [ ] ",
        (TodoStyle::MarkdownBracket, false) => "[x] ", (TodoStyle::MarkdownBracket, true) => "[ ] ",
    };
    Some(format!("{lead}{prefix}{}", &trimmed[plen..]))
}

pub fn toggle_or_add_todo_prefix(line: &str) -> String {
    let clean = line.strip_suffix('\r').unwrap_or(line);
    toggle_single_checklist_line(clean).unwrap_or_else(|| { let (l, t) = split_leading_ws(clean); format!("{l}☐ {t}") })
}

pub fn toggle_checklist_line(content: &str, line_idx: usize) -> Option<String> {
    let mut parts: Vec<String> = content.split('\n').map(str::to_string).collect();
    let target = parts.get_mut(line_idx)?;
    let toggled = toggle_single_checklist_line(target)?;
    *target = if target.ends_with('\r') { format!("{toggled}\r") } else { toggled };
    Some(parts.join("\n"))
}

pub fn normalize_crlf(s: &str) -> String { normalize_lf(s).replace('\n', "\r\n") }
pub fn normalize_lf(s: &str) -> String { s.replace("\r\n", "\n").replace('\r', "\n") }
pub fn card_height_for_lines(lines: &[ParsedMemoLine]) -> f32 {
    if lines.len() <= 4 { 144.0 } else { (144.0 + (lines.len().min(8) - 4) as f32 * 20.0).min(224.0) }
}

#[derive(Debug, Clone)] pub struct ThumbBitmap { pub width: u32, pub height: u32, pub bgra: Vec<u8> }

#[derive(Debug, Clone)]
pub struct TextSnippet {
    pub id: String, pub text: String, pub preview: String,
    pub time: f64, pub last_used_time: f64, pub is_url: bool, pub color: Option<Rgba>, pub pinned: bool,
}
impl TextSnippet {
    pub fn new(text: String, timestamp: Option<f64>, snippet_id: Option<String>) -> Self {
        let (tr, ts) = (text.trim(), timestamp.unwrap_or_else(now_unix_secs));
        let lower = tr.get(..8).unwrap_or(tr).to_ascii_lowercase();
        Self {
            id: snippet_id.unwrap_or_else(new_uuid_v4),
            preview: tr.split_whitespace().collect::<Vec<_>>().join(" "),
            is_url: lower.starts_with("http://") || lower.starts_with("https://"),
            color: parse_color_token(tr), text, time: ts, last_used_time: ts, pinned: false,
        }
    }
    pub fn with_last_used(mut self, lu: Option<f64>) -> Self { self.last_used_time = lu.unwrap_or(self.time); self }
    pub fn with_pinned(mut self, p: bool) -> Self { self.pinned = p; self }
    pub fn time_ago_str(&self, now: f64, is_zh: bool) -> String { format_time_ago(now - self.last_used_time, is_zh) }
}

#[derive(Debug, Clone)]
pub struct MemoData {
    pub content: String, pub lines: Vec<ParsedMemoLine>, pub todo_progress: (usize, usize),
    pub color_idx: u8, pub pinned_desktop: bool, pub desktop_topmost: bool,
    pub desktop_rect: Option<DesktopRect>, pub desktop_dpi: Option<u32>,
    pub shaded: bool, pub opacity: u8, pub updated_time: f64, pub hovered_check_line: Option<usize>,
}
impl MemoData {
    pub fn refresh_parsed(&mut self) {
        self.lines = parse_memo_lines(&self.content);
        self.todo_progress = memo_todo_progress(&self.lines);
    }
}

#[derive(Debug, Clone)]
pub struct ShotData {
    pub path: PathBuf, pub photo_w: f32, pub photo_h: f32, pub orig_w: u32, pub orig_h: u32,
    pub thumb: Option<ThumbBitmap>, pub thumb_gen: u64,
    pub selected_order: Option<u32>, pub ocr_text: Option<String>, pub pinned_desktop: bool, pub starred: bool,
}

#[derive(Debug, Default, Clone)]
pub struct ClipPageData {
    pub page_index: usize, pub scroll_y: f32, pub target_scroll_y: f32,
    pub hovered_row: Option<usize>, pub hovered_del_row: Option<usize>, pub hovered_pin_row: Option<usize>,
    pub copied_row: Option<usize>, pub copied_row_time: f64,
    pub selected_ids: HashSet<String>, pub multi_select: bool, pub last_selected_row: Option<usize>,
}
impl ClipPageData {
    pub fn new(page_index: usize) -> Self { Self { page_index, ..Default::default() } }
    pub fn max_scroll_y(&self, item_count: usize, card_h: f32) -> f32 { (item_count as f32 * ROW_HEIGHT - (card_h - HEADER_HEIGHT - 6.0)).max(0.0) }
    pub fn clamp_scroll(&mut self, item_count: usize, card_h: f32) {
        let max_s = self.max_scroll_y(item_count, card_h);
        self.target_scroll_y = self.target_scroll_y.clamp(0.0, max_s);
        self.scroll_y = self.scroll_y.clamp(0.0, max_s);
    }
    pub fn clear_selection(&mut self) { self.selected_ids.clear(); self.multi_select = false; self.last_selected_row = None; }
}

#[derive(Debug, Clone)]
pub enum CardBody { Memo(MemoData), Shot(ShotData), ClipPage(ClipPageData) }

#[derive(Debug, Default, Clone)]
pub struct CardAnim {
    pub tilt: f32, pub swing: f32, pub swing_vel: f32, pub falling: bool,
    pub fall_progress: f32, pub fall_duration: f32, pub dragging: bool,
    pub hovered: bool, pub hover_t: f32, pub pressed: bool,
    pub press_start_time: f64, pub press_scale: f32,
    pub anchor_x: Option<f32>, pub target_x: Option<f32>, pub copied_time: f64,
}
fn approach(cur: &mut f32, target: f32, rate: f32) -> bool {
    if (*cur - target).abs() > 0.005 { *cur += (target - *cur) * rate.min(1.0); true } else { *cur = target; false }
}
impl CardAnim {
    fn new(tilt: f32, swing: f32) -> Self { Self { tilt, swing, fall_duration: 0.55, press_scale: 1.0, ..Default::default() } }
    pub fn nudge(&mut self, deg: f32) { if !self.falling && !self.dragging { self.swing += deg; } }
    pub fn update(&mut self, dt: f32, now: f64) -> bool {
        let mut active = false;
        if self.falling {
            active = true;
            self.fall_progress = (self.fall_progress + dt / self.fall_duration).min(1.0);
        } else if self.swing.abs() > 0.01 || self.swing_vel.abs() > 0.01 {
            active = true;
            self.swing_vel += (-42.0 * self.swing - 3.2 * self.swing_vel) * dt;
            self.swing += self.swing_vel * dt;
            if self.swing.abs() < 0.01 && self.swing_vel.abs() < 0.01 { (self.swing, self.swing_vel) = (0.0, 0.0); }
        }
        active |= approach(&mut self.hover_t, if self.hovered && !self.pressed && !self.falling { 1.0 } else { 0.0 }, dt * 18.0);
        if let (Some(ax), Some(tx)) = (self.anchor_x, self.target_x) {
            if (tx - ax).abs() > 0.35 && !self.falling { self.anchor_x = Some(ax + (tx - ax) * (dt * 16.0).min(1.0)); active = true; }
            else { self.anchor_x = Some(tx); }
        }
        let target_ps = if self.pressed { (1.0 - (((now - self.press_start_time).max(0.0) as f32) / 0.45) * 0.05).max(0.95) } else { 1.0 };
        active | approach(&mut self.press_scale, target_ps, dt * 15.0) | (fade_alpha(self.copied_time, now) > 0.0)
    }
}

#[derive(Debug, Clone)]
pub struct Card { pub id: String, pub created_time: f64, pub last_used_time: f64, pub card_w: f32, pub card_h: f32, pub anim: CardAnim, pub body: CardBody }
impl Card {
    pub fn new_clip_page(page_index: usize) -> Self {
        let now = now_unix_secs();
        Self { id: format!("text_page_{page_index}_{}", next_rand_u64() % 1_000_000), created_time: now, last_used_time: now, card_w: NOTE_CARD_WIDTH, card_h: NOTE_CARD_HEIGHT, anim: CardAnim::new(rand_range_f32(-1.5, 1.5), 0.0), body: CardBody::ClipPage(ClipPageData::new(page_index)) }
    }
    pub fn new_screenshot(path: PathBuf, thumb: ThumbBitmap, pw: f32, ph: f32, ow: u32, oh: u32) -> Self {
        let (now, (cw, ch)) = (now_unix_secs(), calculate_card_size(pw, ph));
        Self { id: format!("shot_{}", next_rand_u64() % 1_000_000_000), created_time: now, last_used_time: now, card_w: cw, card_h: ch, anim: CardAnim::new(rand_range_f32(-2.2, 2.2), 18.0), body: CardBody::Shot(ShotData { path, photo_w: pw, photo_h: ph, orig_w: ow, orig_h: oh, thumb: Some(thumb), thumb_gen: 1, selected_order: None, ocr_text: None, pinned_desktop: false, starred: false }) }
    }
    pub fn from_memo_record(rec: &MemoRecord) -> Self {
        let lines = parse_memo_lines(&rec.content);
        let todo_progress = memo_todo_progress(&lines);
        Self {
            id: rec.id.clone(), created_time: rec.created_time, last_used_time: rec.updated_time,
            card_w: MEMO_CARD_WIDTH, card_h: card_height_for_lines(&lines), anim: CardAnim::new(rand_range_f32(-1.8, 1.8), 8.0),
            body: CardBody::Memo(MemoData { content: rec.content.clone(), lines, todo_progress, color_idx: rec.color_idx % 4, pinned_desktop: rec.pinned_desktop, desktop_topmost: rec.desktop_topmost, desktop_rect: rec.desktop_rect, desktop_dpi: rec.desktop_dpi, shaded: rec.shaded, opacity: rec.opacity.max(90), updated_time: rec.updated_time, hovered_check_line: None }),
        }
    }
    pub fn new_memo(content: String, color_idx: u8) -> Self {
        let now = now_unix_secs();
        let mut c = Self::from_memo_record(&MemoRecord { id: new_uuid_v4(), content, color_idx: color_idx % 4, created_time: now, updated_time: now, pinned_desktop: false, desktop_topmost: true, desktop_rect: None, desktop_dpi: None, shaded: false, opacity: 255 });
        c.anim.swing = 14.0;
        c
    }
    pub fn to_memo_record(&self) -> Option<MemoRecord> {
        let CardBody::Memo(m) = &self.body else { return None };
        Some(MemoRecord { id: self.id.clone(), content: m.content.clone(), color_idx: m.color_idx % 4, created_time: self.created_time, updated_time: m.updated_time, pinned_desktop: m.pinned_desktop, desktop_topmost: m.desktop_topmost, desktop_rect: m.desktop_rect, desktop_dpi: m.desktop_dpi, shaded: m.shaded, opacity: m.opacity })
    }
    pub fn is_memo(&self) -> bool { matches!(self.body, CardBody::Memo(_)) }
    pub fn is_shot(&self) -> bool { matches!(self.body, CardBody::Shot(_)) }
    pub fn is_clip(&self) -> bool { matches!(self.body, CardBody::ClipPage(_)) }
    pub fn as_memo(&self) -> Option<&MemoData> { match &self.body { CardBody::Memo(m) => Some(m), _ => None } }
    pub fn as_memo_mut(&mut self) -> Option<&mut MemoData> { match &mut self.body { CardBody::Memo(m) => Some(m), _ => None } }
    pub fn as_shot(&self) -> Option<&ShotData> { match &self.body { CardBody::Shot(s) => Some(s), _ => None } }
    pub fn as_shot_mut(&mut self) -> Option<&mut ShotData> { match &mut self.body { CardBody::Shot(s) => Some(s), _ => None } }
    pub fn as_clip(&self) -> Option<&ClipPageData> { match &self.body { CardBody::ClipPage(c) => Some(c), _ => None } }
    pub fn as_clip_mut(&mut self) -> Option<&mut ClipPageData> { match &mut self.body { CardBody::ClipPage(c) => Some(c), _ => None } }
    pub fn with_last_used_time(mut self, ts: f64) -> Self { self.last_used_time = ts; self }
    pub fn update_memo_content(&mut self, content: String) {
        if let CardBody::Memo(m) = &mut self.body {
            m.content = content; m.refresh_parsed();
            m.updated_time = now_unix_secs(); self.last_used_time = m.updated_time; self.card_h = card_height_for_lines(&m.lines);
        }
    }
    pub fn sync_clip_height(&mut self, count: usize) {
        if let CardBody::ClipPage(c) = &mut self.body {
            self.card_h = if count <= 5 { NOTE_CARD_HEIGHT } else { NOTE_CARD_HEIGHT + (count - 5) as f32 * ROW_HEIGHT };
            c.clamp_scroll(count, self.card_h);
        }
    }
    pub fn update_physics(&mut self, dt: f32, now: f64, page_len: usize) -> bool {
        let mut active = self.anim.update(dt, now);
        if let CardBody::ClipPage(c) = &mut self.body {
            let diff = c.target_scroll_y - c.scroll_y;
            if diff.abs() > 0.3 { c.scroll_y += diff * (dt * 16.0).min(1.0); active = true; } else { c.scroll_y = c.target_scroll_y; }
            c.clamp_scroll(page_len, self.card_h);
            active |= fade_alpha(c.copied_row_time, now) > 0.0;
        }
        active
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_toggle_mixed_checklist_lines() {
        let content = "会议待办\r\n☐ 联系供应商\r\n- [x] 发周报\r\n[ ] 买咖啡\r\n备注";
        let lines = parse_memo_lines(content);
        assert_eq!(lines.len(), 5);
        assert_eq!(memo_todo_progress(&lines), (1, 3));
        assert_eq!(lines[1].kind, MemoLineKind::Todo { checked: false });
        assert_eq!(lines[2].kind, MemoLineKind::Todo { checked: true });

        let after1 = toggle_checklist_line(content, 1).unwrap();
        assert!(after1.contains("\r\n☑ 联系供应商\r\n"));
        assert_eq!(toggle_or_add_todo_prefix("  买牛奶"), "  ☐ 买牛奶");
        assert_eq!(toggle_or_add_todo_prefix("  ☐ 买牛奶"), "  ☑ 买牛奶");
        assert_eq!(checklist_prefix_utf16_len("  ☐ 测试"), Some((4, false)));
    }

    #[test]
    fn dynamic_clip_height_url_color_and_physics() {
        let mut card = Card::new_clip_page(0);
        assert_eq!(card.card_h, 144.0);
        card.sync_clip_height(10);
        assert_eq!(card.card_h, 254.0);

        let url = TextSnippet::new("https://example.com/1".into(), Some(1000.0), None);
        assert!(url.is_url);
        assert_eq!(parse_color_token("#3b82f6"), Some(Rgba::rgb(59, 130, 246)));
        assert_eq!(parse_color_token("#f80"), Some(Rgba::rgb(255, 136, 0)));
        assert_eq!(parse_color_token("rgb(12, 34, 56)"), Some(Rgba::rgb(12, 34, 56)));

        let now = now_unix_secs();
        for _ in 0..400 {
            card.update_physics(0.016, now + 5.0, 0);
        }
        assert!(!card.update_physics(0.016, now + 5.0, 0));
        assert_eq!(card.anim.swing, 0.0);
    }

    #[test]
    fn time_ago_bilingual_after_copy_renewal() {
        let now = 2_000_000_000.0;
        let created = now - 42.0 * 3600.0;
        let mut snip = TextSnippet::new("hello".into(), Some(created), None);
        assert_eq!(snip.time_ago_str(now, true), "1d");
        snip.last_used_time = now;
        assert_eq!(snip.time_ago_str(now, true), "刚刚");
        assert_eq!(snip.time_ago_str(now, false), "now");
    }
}
