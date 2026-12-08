use std::fs;
use std::path::Path;
use serde::{Deserialize, Serialize};

use crate::model::{new_uuid_v4, now_unix_secs, Rgba};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct DesktopRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

fn default_true() -> bool {
    true
}

fn default_version() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MemoRecord {
    pub id: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub color_idx: u8,
    #[serde(default)]
    pub created_time: f64,
    #[serde(default)]
    pub updated_time: f64,
    #[serde(default)]
    pub pinned_desktop: bool,
    #[serde(default = "default_true")]
    pub desktop_topmost: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop_rect: Option<DesktopRect>,
}

impl MemoRecord {
    pub fn new(content: String, color_idx: u8) -> Self {
        let now = now_unix_secs();
        Self {
            id: new_uuid_v4(),
            content,
            color_idx: color_idx % 4,
            created_time: now,
            updated_time: now,
            pinned_desktop: false,
            desktop_topmost: true,
            desktop_rect: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NotesStore {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub memos: Vec<MemoRecord>,
}

impl Default for NotesStore {
    fn default() -> Self {
        Self {
            version: 1,
            memos: Vec::new(),
        }
    }
}

impl NotesStore {
    pub fn load_from_file(path: &Path) -> Self {
        if !path.exists() {
            return Self::default();
        }
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str::<NotesStore>(&raw).unwrap_or_default()
    }

    pub fn save_to_file(&self, path: &Path) {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let tmp = path.with_extension("json.tmp");
            if fs::write(&tmp, json.as_bytes()).is_ok() {
                if fs::rename(&tmp, path).is_err() {
                    let _ = fs::write(path, json.as_bytes());
                    let _ = fs::remove_file(&tmp);
                }
            } else {
                let _ = fs::write(path, json.as_bytes());
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct MemoPalette {
    pub bg_top: Rgba,
    pub bg_bot: Rgba,
    pub header: Rgba,
    pub border: Rgba,
    pub fold: Rgba,
    pub text: Rgba,
    pub subtext: Rgba,
    pub accent: Rgba,
}

pub const MEMO_PALETTES: [MemoPalette; 4] = [
    // 0: 暖米白 Warm Ivory
    MemoPalette {
        bg_top: Rgba::rgb(253, 250, 245),
        bg_bot: Rgba::rgb(247, 241, 232),
        header: Rgba::rgb(242, 234, 221),
        border: Rgba::rgb(222, 211, 195),
        fold: Rgba::rgb(236, 226, 210),
        text: Rgba::rgb(42, 46, 54),
        subtext: Rgba::rgb(126, 132, 144),
        accent: Rgba::rgb(158, 116, 70),
    },
    // 1: 薄荷绿 Soft Mint
    MemoPalette {
        bg_top: Rgba::rgb(241, 252, 246),
        bg_bot: Rgba::rgb(226, 246, 236),
        header: Rgba::rgb(215, 241, 228),
        border: Rgba::rgb(184, 224, 203),
        fold: Rgba::rgb(202, 235, 217),
        text: Rgba::rgb(36, 52, 44),
        subtext: Rgba::rgb(102, 130, 116),
        accent: Rgba::rgb(34, 134, 84),
    },
    // 2: 淡樱粉 Soft Blush
    MemoPalette {
        bg_top: Rgba::rgb(254, 244, 246),
        bg_bot: Rgba::rgb(252, 231, 236),
        header: Rgba::rgb(249, 221, 228),
        border: Rgba::rgb(236, 196, 207),
        fold: Rgba::rgb(244, 210, 220),
        text: Rgba::rgb(56, 38, 44),
        subtext: Rgba::rgb(138, 108, 118),
        accent: Rgba::rgb(190, 74, 108),
    },
    // 3: 柔薰衣草 Soft Lavender
    MemoPalette {
        bg_top: Rgba::rgb(247, 244, 254),
        bg_bot: Rgba::rgb(237, 231, 252),
        header: Rgba::rgb(229, 221, 249),
        border: Rgba::rgb(206, 194, 238),
        fold: Rgba::rgb(219, 209, 245),
        text: Rgba::rgb(44, 38, 60),
        subtext: Rgba::rgb(118, 110, 144),
        accent: Rgba::rgb(112, 78, 190),
    },
];

pub fn memo_palette(idx: u8) -> &'static MemoPalette {
    &MEMO_PALETTES[(idx as usize) % MEMO_PALETTES.len()]
}

pub fn memo_color_name(idx: u8, is_zh: bool) -> &'static str {
    match (idx % 4, is_zh) {
        (0, true) => "暖米白",
        (0, false) => "Warm Ivory",
        (1, true) => "薄荷绿",
        (1, false) => "Soft Mint",
        (2, true) => "淡樱粉",
        (2, false) => "Soft Blush",
        (_, true) => "柔薰衣草",
        (_, false) => "Soft Lavender",
    }
}

#[inline]
pub fn rgb_to_colorref(c: Rgba) -> u32 {
    (c.r as u32) | ((c.g as u32) << 8) | ((c.b as u32) << 16)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemoLineKind {
    Plain,
    Todo { checked: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedMemoLine {
    pub line_idx: usize,
    pub kind: MemoLineKind,
    pub text: String,
}

fn split_leading_ws(line: &str) -> (&str, &str) {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let lead_len = line.len() - trimmed.len();
    (&line[..lead_len], trimmed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TodoStyle {
    Box,
    MarkdownDash,
    MarkdownBracket,
}

fn match_todo_prefix(trimmed: &str) -> Option<(usize, bool, TodoStyle)> {
    if let Some(rest) = trimmed.strip_prefix("☐ ") {
        return Some((trimmed.len() - rest.len(), false, TodoStyle::Box));
    }
    if trimmed.starts_with('☐') {
        return Some(('☐'.len_utf8(), false, TodoStyle::Box));
    }
    if let Some(rest) = trimmed.strip_prefix("☑ ") {
        return Some((trimmed.len() - rest.len(), true, TodoStyle::Box));
    }
    if trimmed.starts_with('☑') {
        return Some(('☑'.len_utf8(), true, TodoStyle::Box));
    }
    if let Some(rest) = trimmed.strip_prefix("- [ ] ") {
        return Some((trimmed.len() - rest.len(), false, TodoStyle::MarkdownDash));
    }
    if let Some(rest) = trimmed.strip_prefix("- [x] ") {
        return Some((trimmed.len() - rest.len(), true, TodoStyle::MarkdownDash));
    }
    if let Some(rest) = trimmed.strip_prefix("- [X] ") {
        return Some((trimmed.len() - rest.len(), true, TodoStyle::MarkdownDash));
    }
    if let Some(rest) = trimmed.strip_prefix("[ ] ") {
        return Some((trimmed.len() - rest.len(), false, TodoStyle::MarkdownBracket));
    }
    if let Some(rest) = trimmed.strip_prefix("[x] ") {
        return Some((trimmed.len() - rest.len(), true, TodoStyle::MarkdownBracket));
    }
    if let Some(rest) = trimmed.strip_prefix("[X] ") {
        return Some((trimmed.len() - rest.len(), true, TodoStyle::MarkdownBracket));
    }
    None
}

pub fn parse_memo_lines(content: &str) -> Vec<ParsedMemoLine> {
    if content.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (idx, raw) in content.split('\n').enumerate() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let (_, trimmed) = split_leading_ws(line);
        if let Some((plen, checked, _)) = match_todo_prefix(trimmed) {
            out.push(ParsedMemoLine {
                line_idx: idx,
                kind: MemoLineKind::Todo { checked },
                text: trimmed[plen..].trim_end().to_string(),
            });
        } else {
            out.push(ParsedMemoLine {
                line_idx: idx,
                kind: MemoLineKind::Plain,
                text: line.trim().to_string(),
            });
        }
    }
    out
}

pub fn checklist_prefix_utf16_len(line: &str) -> Option<(usize, bool)> {
    let clean = line.strip_suffix('\r').unwrap_or(line);
    let (lead, trimmed) = split_leading_ws(clean);
    let (plen, checked, _) = match_todo_prefix(trimmed)?;
    let prefix_utf16 = lead.encode_utf16().count() + trimmed[..plen].encode_utf16().count();
    Some((prefix_utf16, checked))
}

pub fn toggle_single_checklist_line(line: &str) -> Option<String> {
    let clean = line.strip_suffix('\r').unwrap_or(line);
    let (lead, trimmed) = split_leading_ws(clean);
    let (plen, checked, style) = match_todo_prefix(trimmed)?;
    let rest = &trimmed[plen..];
    let new_prefix = match (style, checked) {
        (TodoStyle::Box, false) => "☑ ",
        (TodoStyle::Box, true) => "☐ ",
        (TodoStyle::MarkdownDash, false) => "- [x] ",
        (TodoStyle::MarkdownDash, true) => "- [ ] ",
        (TodoStyle::MarkdownBracket, false) => "[x] ",
        (TodoStyle::MarkdownBracket, true) => "[ ] ",
    };
    Some(format!("{lead}{new_prefix}{rest}"))
}

pub fn toggle_or_add_todo_prefix(line: &str) -> String {
    let clean = line.strip_suffix('\r').unwrap_or(line);
    if let Some(toggled) = toggle_single_checklist_line(clean) {
        return toggled;
    }
    let (lead, trimmed) = split_leading_ws(clean);
    format!("{lead}☐ {trimmed}")
}

pub fn toggle_checklist_line(content: &str, line_idx: usize) -> Option<String> {
    let parts: Vec<&str> = content.split('\n').collect();
    let target = *parts.get(line_idx)?;
    let has_cr = target.ends_with('\r');
    let toggled = toggle_single_checklist_line(target)?;
    let mut rebuilt = String::with_capacity(content.len() + 8);
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            rebuilt.push('\n');
        }
        if i == line_idx {
            rebuilt.push_str(&toggled);
            if has_cr {
                rebuilt.push('\r');
            }
        } else {
            rebuilt.push_str(part);
        }
    }
    Some(rebuilt)
}

pub fn normalize_crlf(s: &str) -> String {
    let lf = normalize_lf(s);
    lf.replace('\n', "\r\n")
}

pub fn normalize_lf(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

pub fn card_height_for_memo(content: &str) -> f32 {
    let lines = parse_memo_lines(content);
    let count = lines.iter().filter(|l| !l.text.is_empty() || matches!(l.kind, MemoLineKind::Todo { .. })).count().max(lines.len());
    if count <= 4 {
        144.0
    } else {
        (144.0 + ((count.min(8) - 4) as f32) * 20.0).min(224.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_toggle_mixed_checklist_lines() {
        let content = "会议待办\r\n☐ 联系供应商\r\n- [x] 发周报\r\n[ ] 买咖啡\r\n备注：下午三点";
        let lines = parse_memo_lines(content);
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[0].kind, MemoLineKind::Plain);
        assert_eq!(lines[0].text, "会议待办");
        assert_eq!(lines[1].kind, MemoLineKind::Todo { checked: false });
        assert_eq!(lines[1].text, "联系供应商");
        assert_eq!(lines[2].kind, MemoLineKind::Todo { checked: true });
        assert_eq!(lines[2].text, "发周报");
        assert_eq!(lines[3].kind, MemoLineKind::Todo { checked: false });
        assert_eq!(lines[3].text, "买咖啡");
        assert_eq!(lines[4].kind, MemoLineKind::Plain);

        let after1 = toggle_checklist_line(content, 1).unwrap();
        assert!(after1.contains("\r\n☑ 联系供应商\r\n"));
        let after2 = toggle_checklist_line(&after1, 2).unwrap();
        assert!(after2.contains("\r\n- [ ] 发周报\r\n"));
        assert!(toggle_checklist_line(&after2, 0).is_none());

        assert_eq!(toggle_or_add_todo_prefix("  买牛奶"), "  ☐ 买牛奶");
        assert_eq!(toggle_or_add_todo_prefix("  ☐ 买牛奶"), "  ☑ 买牛奶");
        assert_eq!(toggle_or_add_todo_prefix("  ☑ 买牛奶"), "  ☐ 买牛奶");

        let (plen, checked) = checklist_prefix_utf16_len("  ☐ 测试").unwrap();
        assert!(!checked);
        assert_eq!(plen, 4); // two spaces + ☐ (1 UTF-16 code unit) + space
    }

    #[test]
    fn notes_store_atomic_roundtrip() {
        let dir = std::env::temp_dir().join(format!("clipline_notes_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let file = dir.join("notes.json");

        let mut rec = MemoRecord::new("项目清单\n☐ 写测试\n☑ 已验证".to_string(), 1);
        rec.pinned_desktop = true;
        rec.desktop_rect = Some(DesktopRect {
            x: 120,
            y: 180,
            w: 280,
            h: 240,
        });

        let store = NotesStore {
            version: 1,
            memos: vec![rec.clone()],
        };
        store.save_to_file(&file);

        let loaded = NotesStore::load_from_file(&file);
        assert_eq!(loaded.version, 1);
        assert_eq!(loaded.memos.len(), 1);
        let l = &loaded.memos[0];
        assert_eq!(l.id, rec.id);
        assert_eq!(l.content, rec.content);
        assert_eq!(l.color_idx, rec.color_idx);
        assert_eq!(l.pinned_desktop, rec.pinned_desktop);
        assert_eq!(l.desktop_topmost, rec.desktop_topmost);
        assert_eq!(l.desktop_rect, rec.desktop_rect);
        assert!((l.created_time - rec.created_time).abs() < 1e-3);
        assert!((l.updated_time - rec.updated_time).abs() < 1e-3);
        let _ = fs::remove_dir_all(&dir);
    }
}
