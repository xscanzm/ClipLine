use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use crate::config::{Config, SnippetRecord, StoredV2};
use crate::memo::{toggle_checklist_line, DesktopRect, NotesStore};
use crate::model::{now_unix_secs, CardItem, TextSnippet, ThumbBitmap};

pub const MAX_SCREENSHOTS: usize = 10;
pub const MAX_TEXT_SNIPPETS: usize = 20;
pub const PAGE_CAPACITY: usize = 10;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct PurgeResult {
    pub removed_screenshots: Vec<PathBuf>,
    pub removed_snippets: usize,
}

impl PurgeResult {
    pub fn is_empty(&self) -> bool {
        self.removed_screenshots.is_empty() && self.removed_snippets == 0
    }
}

fn file_mtime_unix_secs(path: &Path, fallback: f64) -> f64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64().min(fallback))
        .unwrap_or(fallback)
}

pub struct LineState {
    pub memos: Vec<CardItem>,
    pub screenshots: Vec<CardItem>,
    pub text_snippets: Vec<TextSnippet>,
    pub note_card_1: CardItem,
    pub note_card_2: CardItem,
    pub falling_notes: Vec<CardItem>,
    pub dragging_id: Option<String>,
    pub max_screenshots: usize,
}

impl Default for LineState {
    fn default() -> Self {
        Self::new(MAX_SCREENSHOTS)
    }
}

impl LineState {
    pub fn new(max_screenshots: usize) -> Self {
        Self {
            memos: Vec::new(),
            screenshots: Vec::new(),
            text_snippets: Vec::new(),
            note_card_1: CardItem::new_note(0),
            note_card_2: CardItem::new_note(1),
            falling_notes: Vec::new(),
            dragging_id: None,
            max_screenshots: if max_screenshots == 0 { MAX_SCREENSHOTS } else { max_screenshots },
        }
    }

    pub fn sync_note_cards(&mut self) {
        let total = self.text_snippets.len();
        if total > 0 {
            let end1 = total.min(PAGE_CAPACITY);
            self.note_card_1.set_snippets(self.text_snippets[0..end1].to_vec());
            // Keep selected IDs only for snippets still in card 1
            self.note_card_1.selected_snippet_ids.retain(|id| {
                self.note_card_1.snippets.iter().any(|s| &s.id == id)
            });

            if total > PAGE_CAPACITY {
                let end2 = total.min(MAX_TEXT_SNIPPETS);
                self.note_card_2.set_snippets(self.text_snippets[PAGE_CAPACITY..end2].to_vec());
                self.note_card_2.selected_snippet_ids.retain(|id| {
                    self.note_card_2.snippets.iter().any(|s| &s.id == id)
                });
            } else {
                self.note_card_2.set_snippets(Vec::new());
                self.note_card_2.clear_snippet_selection();
            }
        } else {
            self.note_card_1.set_snippets(Vec::new());
            self.note_card_1.clear_snippet_selection();
            self.note_card_2.set_snippets(Vec::new());
            self.note_card_2.clear_snippet_selection();
        }
    }

    /// Returns ordered immutable references of all visible cards on the rope:
    /// Memos (leftmost) -> Screenshots -> Note Card #1 -> Note Card #2 -> Falling Notes.
    pub fn visible_cards(&self) -> Vec<&CardItem> {
        let mut out =
            Vec::with_capacity(self.memos.len() + self.screenshots.len() + 2 + self.falling_notes.len());
        for m in &self.memos {
            out.push(m);
        }
        for s in &self.screenshots {
            out.push(s);
        }
        if !self.text_snippets.is_empty() {
            out.push(&self.note_card_1);
            if self.text_snippets.len() > PAGE_CAPACITY {
                out.push(&self.note_card_2);
            }
        }
        for fn_card in &self.falling_notes {
            out.push(fn_card);
        }
        out
    }

    pub fn visible_cards_mut(&mut self) -> Vec<&mut CardItem> {
        let has_note_1 = !self.text_snippets.is_empty();
        let has_note_2 = self.text_snippets.len() > PAGE_CAPACITY;
        let mut out =
            Vec::with_capacity(self.memos.len() + self.screenshots.len() + 2 + self.falling_notes.len());
        for m in &mut self.memos {
            out.push(m);
        }
        for s in &mut self.screenshots {
            out.push(s);
        }
        if has_note_1 {
            out.push(&mut self.note_card_1);
            if has_note_2 {
                out.push(&mut self.note_card_2);
            }
        }
        for fn_card in &mut self.falling_notes {
            out.push(fn_card);
        }
        out
    }

    pub fn live_history_count(&self) -> usize {
        let shot_live = self.screenshots.iter().filter(|s| !s.falling).count();
        let note_live = if self.text_snippets.is_empty() {
            0
        } else if self.text_snippets.len() > PAGE_CAPACITY {
            2
        } else {
            1
        };
        shot_live + note_live
    }

    pub fn live_count(&self) -> usize {
        let memo_live = self.memos.iter().filter(|m| !m.falling).count();
        memo_live + self.live_history_count()
    }

    pub fn find_card(&self, card_id: &str) -> Option<&CardItem> {
        self.visible_cards().into_iter().find(|c| c.id == card_id)
    }

    pub fn find_card_mut(&mut self, card_id: &str) -> Option<&mut CardItem> {
        self.visible_cards_mut().into_iter().find(|c| c.id == card_id)
    }

    pub fn hang_text(&mut self, text: &str) -> Option<String> {
        let cleaned = text.trim();
        if cleaned.is_empty() {
            return None;
        }

        if self.note_card_1.falling {
            self.note_card_1 = CardItem::new_note(0);
        }
        if self.note_card_2.falling {
            self.note_card_2 = CardItem::new_note(1);
        }

        if let Some(pos) = self.text_snippets.iter().position(|s| s.text == cleaned) {
            let mut existing = self.text_snippets.remove(pos);
            let now = now_unix_secs();
            existing.time = now;
            existing.last_used_time = now;
            self.text_snippets.insert(0, existing);
        } else {
            self.text_snippets.insert(0, TextSnippet::new(cleaned.to_string(), None, None));
        }

        if self.text_snippets.len() > MAX_TEXT_SNIPPETS {
            self.text_snippets.truncate(MAX_TEXT_SNIPPETS);
        }

        self.sync_note_cards();
        self.note_card_1.nudge(3.0);
        Some(self.note_card_1.id.clone())
    }

    pub fn remove_snippet(&mut self, snippet_id: &str) -> bool {
        let prev = self.text_snippets.len();
        self.text_snippets.retain(|s| s.id != snippet_id);
        if self.text_snippets.len() != prev {
            self.sync_note_cards();
            true
        } else {
            false
        }
    }

    pub fn hang_screenshot(&mut self, path: PathBuf, thumb: ThumbBitmap, photo_w: f32, photo_h: f32) -> (Option<String>, Vec<PathBuf>) {
        let norm = normalize_path_key(&path);
        if let Some(existing) = self.screenshots.iter_mut().find(|s| {
            !s.falling && s.path.as_ref().map(|p| normalize_path_key(p) == norm).unwrap_or(false)
        }) {
            existing.last_used_time = now_unix_secs();
            return (Some(existing.id.clone()), Vec::new());
        }

        let item = CardItem::new_screenshot(path, thumb, photo_w, photo_h);
        let id = item.id.clone();
        self.screenshots.insert(0, item);
        let mut evicted = Vec::new();
        while self.screenshots.len() > self.max_screenshots {
            if let Some(popped) = self.screenshots.pop() {
                if let Some(p) = popped.path {
                    evicted.push(p);
                }
            }
        }
        (Some(id), evicted)
    }

    pub fn update_screenshot_thumb(&mut self, path: &Path, thumb: ThumbBitmap, photo_w: f32, photo_h: f32) -> bool {
        let norm = normalize_path_key(path);
        let mut updated = false;
        for s in &mut self.screenshots {
            if !s.falling && s.path.as_ref().map(|p| normalize_path_key(p) == norm).unwrap_or(false) {
                s.set_thumbnail(thumb.clone(), photo_w, photo_h);
                updated = true;
            }
        }
        updated
    }

    pub fn drop_card(&mut self, card_id: &str) -> bool {
        if card_id == self.note_card_1.id {
            if self.text_snippets.is_empty() {
                return false;
            }
            let mut falling = std::mem::replace(&mut self.note_card_1, CardItem::new_note(0));
            falling.falling = true;
            falling.fall_progress = 0.0;
            self.falling_notes.push(falling);

            let drain_count = self.text_snippets.len().min(PAGE_CAPACITY);
            self.text_snippets.drain(0..drain_count);
            self.sync_note_cards();
            return true;
        }

        if card_id == self.note_card_2.id {
            if self.text_snippets.len() <= PAGE_CAPACITY {
                return false;
            }
            let mut falling = std::mem::replace(&mut self.note_card_2, CardItem::new_note(1));
            falling.falling = true;
            falling.fall_progress = 0.0;
            self.falling_notes.push(falling);

            self.text_snippets.truncate(PAGE_CAPACITY);
            self.sync_note_cards();
            return true;
        }

        if let Some(shot) = self.screenshots.iter_mut().find(|s| s.id == card_id && !s.falling) {
            shot.falling = true;
            shot.fall_progress = 0.0;
            shot.selected = false;
            return true;
        }

        false
    }

    pub fn add_memo(&mut self, content: String, color_idx: u8) -> String {
        let mut card = CardItem::new_memo(content, color_idx);
        card.nudge(2.0);
        let id = card.id.clone();
        self.memos.insert(0, card);
        id
    }

    pub fn update_memo_content(&mut self, memo_id: &str, content: String) -> bool {
        if let Some(m) = self.memos.iter_mut().find(|m| m.id == memo_id && !m.falling) {
            m.update_memo_content(content);
            true
        } else {
            false
        }
    }

    pub fn set_memo_color(&mut self, memo_id: &str, color_idx: u8) -> bool {
        if let Some(m) = self.memos.iter_mut().find(|m| m.id == memo_id && !m.falling) {
            m.memo_color_idx = color_idx % 4;
            m.memo_updated_time = now_unix_secs();
            true
        } else {
            false
        }
    }

    pub fn set_memo_pinned(&mut self, memo_id: &str, pinned: bool) -> bool {
        if let Some(m) = self.memos.iter_mut().find(|m| m.id == memo_id && !m.falling) {
            m.memo_pinned = pinned;
            m.memo_updated_time = now_unix_secs();
            true
        } else {
            false
        }
    }

    pub fn set_memo_topmost(&mut self, memo_id: &str, topmost: bool) -> bool {
        if let Some(m) = self.memos.iter_mut().find(|m| m.id == memo_id && !m.falling) {
            m.memo_topmost = topmost;
            true
        } else {
            false
        }
    }

    pub fn set_memo_desktop_rect(&mut self, memo_id: &str, rect: DesktopRect) -> bool {
        if let Some(m) = self.memos.iter_mut().find(|m| m.id == memo_id && !m.falling) {
            m.memo_desktop_rect = Some(rect);
            true
        } else {
            false
        }
    }

    pub fn toggle_memo_checklist_line(&mut self, memo_id: &str, line_idx: usize) -> Option<String> {
        let m = self.memos.iter_mut().find(|m| m.id == memo_id && !m.falling)?;
        let updated = toggle_checklist_line(&m.memo_content, line_idx)?;
        m.update_memo_content(updated.clone());
        m.nudge(1.8);
        Some(updated)
    }

    pub fn remove_memo_immediately(&mut self, memo_id: &str) -> bool {
        let prev = self.memos.len();
        self.memos.retain(|m| m.id != memo_id);
        self.memos.len() != prev
    }

    pub fn drop_memo(&mut self, memo_id: &str) -> bool {
        if let Some(m) = self.memos.iter_mut().find(|m| m.id == memo_id && !m.falling) {
            m.falling = true;
            m.fall_progress = 0.0;
            return true;
        }
        false
    }

    pub fn to_notes_store(&self) -> NotesStore {
        NotesStore {
            version: 1,
            memos: self
                .memos
                .iter()
                .filter(|m| !m.falling)
                .map(CardItem::to_memo_record)
                .collect(),
        }
    }

    pub fn restore_memos_from_store(&mut self, store: &NotesStore) {
        self.memos = store.memos.iter().map(CardItem::from_memo_record).collect();
    }

    pub fn clear_all_notes(&mut self) {
        self.text_snippets.clear();
        self.note_card_1 = CardItem::new_note(0);
        self.note_card_2 = CardItem::new_note(1);
        self.falling_notes.clear();
    }

    pub fn clear_all(&mut self) {
        self.clear_all_notes();
        for s in &mut self.screenshots {
            if !s.falling {
                s.falling = true;
                s.fall_progress = 0.0;
                s.selected = false;
            }
        }
    }

    pub fn prune_missing_screenshots(&mut self) -> bool {
        let prev = self.screenshots.len();
        self.screenshots.retain(|s| {
            s.falling || s.path.as_ref().map(|p| p.exists()).unwrap_or(false)
        });
        self.screenshots.len() != prev
    }

    pub fn finalize_falling(&mut self) -> bool {
        let prev_m = self.memos.len();
        let prev_s = self.screenshots.len();
        let prev_n = self.falling_notes.len();
        self.memos.retain(|m| !(m.falling && m.fall_progress >= 1.0));
        self.screenshots.retain(|s| !(s.falling && s.fall_progress >= 1.0));
        self.falling_notes.retain(|n| !(n.falling && n.fall_progress >= 1.0));
        self.memos.len() != prev_m
            || self.screenshots.len() != prev_s
            || self.falling_notes.len() != prev_n
    }

    pub fn update_physics(&mut self, dt: f32, now: f64) -> bool {
        let mut active = false;
        for card in self.visible_cards_mut() {
            if card.update_physics(dt, now) {
                active = true;
            }
        }
        if self.finalize_falling() {
            active = true;
        }
        active
    }

    pub fn get_selected_screenshot_paths(&self) -> Vec<PathBuf> {
        self.screenshots
            .iter()
            .filter(|s| s.selected && !s.falling)
            .filter_map(|s| s.path.clone())
            .filter(|p| p.exists())
            .collect()
    }

    pub fn get_selected_screenshot_count(&self) -> usize {
        self.screenshots.iter().filter(|s| s.selected && !s.falling).count()
    }

    pub fn has_any_selection(&self) -> bool {
        self.get_selected_screenshot_count() > 0
            || !self.note_card_1.selected_snippet_ids.is_empty()
            || !self.note_card_2.selected_snippet_ids.is_empty()
    }

    pub fn clear_all_selections(&mut self) {
        for s in &mut self.screenshots {
            s.selected = false;
        }
        self.note_card_1.clear_snippet_selection();
        self.note_card_2.clear_snippet_selection();
    }

    pub fn clear_selected_screenshots(&mut self, copied_now: f64) {
        for s in &mut self.screenshots {
            if s.selected && !s.falling {
                s.selected = false;
                s.copied_time = copied_now;
                s.last_used_time = copied_now;
                s.nudge(2.5);
            }
        }
    }

    pub fn touch_snippet(&mut self, snippet_id: &str, now: f64) -> bool {
        let mut changed = false;
        for s in &mut self.text_snippets {
            if s.id == snippet_id {
                s.last_used_time = now;
                changed = true;
            }
        }
        for s in &mut self.note_card_1.snippets {
            if s.id == snippet_id {
                s.last_used_time = now;
            }
        }
        for s in &mut self.note_card_2.snippets {
            if s.id == snippet_id {
                s.last_used_time = now;
            }
        }
        changed
    }

    pub fn touch_snippets(&mut self, snippet_ids: &[String], now: f64) -> bool {
        if snippet_ids.is_empty() {
            return false;
        }
        let id_set: HashSet<&str> = snippet_ids.iter().map(|s| s.as_str()).collect();
        let mut changed = false;
        for s in &mut self.text_snippets {
            if id_set.contains(s.id.as_str()) {
                s.last_used_time = now;
                changed = true;
            }
        }
        for s in &mut self.note_card_1.snippets {
            if id_set.contains(s.id.as_str()) {
                s.last_used_time = now;
            }
        }
        for s in &mut self.note_card_2.snippets {
            if id_set.contains(s.id.as_str()) {
                s.last_used_time = now;
            }
        }
        changed
    }

    pub fn touch_screenshot(&mut self, card_id: &str, now: f64) -> bool {
        if let Some(s) = self.screenshots.iter_mut().find(|s| s.id == card_id && !s.falling) {
            s.last_used_time = now;
            true
        } else {
            false
        }
    }

    pub fn purge_expired(&mut self, now: f64, retention_hours: u32) -> PurgeResult {
        if retention_hours == 0 {
            return PurgeResult::default();
        }
        let max_age = (retention_hours as f64) * 3600.0;
        let dragging_id = self.dragging_id.clone();

        let mut removed_screenshots = Vec::new();
        let mut kept_screenshots = Vec::with_capacity(self.screenshots.len());
        for s in self.screenshots.drain(..) {
            let is_dragging = dragging_id.as_deref() == Some(s.id.as_str());
            if s.falling || is_dragging || (now - s.last_used_time) < max_age {
                kept_screenshots.push(s);
            } else if let Some(p) = s.path {
                removed_screenshots.push(p);
            }
        }
        self.screenshots = kept_screenshots;

        let prev_snips = self.text_snippets.len();
        self.text_snippets.retain(|s| (now - s.last_used_time) < max_age);
        let removed_snippets = prev_snips - self.text_snippets.len();
        if removed_snippets > 0 {
            self.sync_note_cards();
        }

        PurgeResult {
            removed_screenshots,
            removed_snippets,
        }
    }

    pub fn to_stored_v2(&self) -> StoredV2 {
        let mut screenshot_last_used = BTreeMap::new();
        let screenshots = self
            .screenshots
            .iter()
            .filter(|s| !s.falling)
            .filter_map(|s| {
                s.path.as_ref().map(|p| {
                    let raw = p.to_string_lossy().to_string();
                    screenshot_last_used.insert(normalize_path_key(p), s.last_used_time);
                    raw
                })
            })
            .collect();
        let snippets = self
            .text_snippets
            .iter()
            .map(|s| SnippetRecord {
                id: s.id.clone(),
                text: s.text.clone(),
                time: s.time,
                last_used_time: Some(s.last_used_time),
            })
            .collect();
        StoredV2 {
            screenshots,
            snippets,
            screenshot_last_used,
        }
    }

    pub fn save_to_config(&self, cfg: &mut Config) {
        cfg.data.stored_v2 = Some(self.to_stored_v2());
        cfg.save();
    }

    pub fn restore_from_config<F>(&mut self, cfg: &Config, mut load_thumb: F)
    where
        F: FnMut(&Path) -> Option<(ThumbBitmap, f32, f32)>,
    {
        self.max_screenshots = if cfg.data.max_screenshots == 0 {
            MAX_SCREENSHOTS
        } else {
            cfg.data.max_screenshots
        };
        self.screenshots.clear();
        self.text_snippets.clear();
        let now = now_unix_secs();

        if let Some(sv2) = &cfg.data.stored_v2 {
            for p_str in &sv2.screenshots {
                if self.screenshots.len() >= self.max_screenshots {
                    break;
                }
                let p = PathBuf::from(p_str);
                if p.exists() {
                    if let Some((thumb, pw, ph)) = load_thumb(&p) {
                        let last_used = sv2
                            .screenshot_last_used
                            .get(&normalize_path_key(&p))
                            .or_else(|| sv2.screenshot_last_used.get(p_str))
                            .copied()
                            .unwrap_or_else(|| file_mtime_unix_secs(&p, now));
                        self.screenshots
                            .push(CardItem::new_screenshot(p, thumb, pw, ph).with_last_used_time(last_used));
                    }
                }
            }
            for rec in &sv2.snippets {
                if !rec.text.trim().is_empty() && self.text_snippets.len() < MAX_TEXT_SNIPPETS {
                    self.text_snippets.push(
                        TextSnippet::new(
                            rec.text.clone(),
                            Some(rec.time),
                            Some(rec.id.clone()),
                        )
                        .with_last_used(rec.last_used_time),
                    );
                }
            }
        } else {
            for p_str in &cfg.data.stored_items {
                if self.screenshots.len() >= self.max_screenshots {
                    break;
                }
                let p = PathBuf::from(p_str);
                if p.exists() {
                    if let Some((thumb, pw, ph)) = load_thumb(&p) {
                        let last_used = file_mtime_unix_secs(&p, now);
                        self.screenshots
                            .push(CardItem::new_screenshot(p, thumb, pw, ph).with_last_used_time(last_used));
                    }
                }
            }
        }

        self.sync_note_cards();
    }
}

pub fn normalize_path_key(path: &Path) -> String {
    let s = path.to_string_lossy().to_ascii_lowercase();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_thumb() -> ThumbBitmap {
        ThumbBitmap {
            width: 100,
            height: 80,
            bgra: vec![255; 100 * 80 * 4],
        }
    }

    #[test]
    fn note_cards_capacity_dedup_and_drop_recovery() {
        let mut line = LineState::default();
        assert_eq!(line.visible_cards().len(), 0);

        for i in 1..=15 {
            line.hang_text(&format!("Snippet {i}"));
        }
        assert_eq!(line.text_snippets.len(), 15);
        assert_eq!(line.visible_cards().len(), 2);
        assert_eq!(line.note_card_1.snippets.len(), 10);
        assert_eq!(line.note_card_2.snippets.len(), 5);
        assert_eq!(line.note_card_1.snippets[0].text, "Snippet 15");

        // Deduplication bumps to top
        line.hang_text("Snippet 3");
        assert_eq!(line.text_snippets.len(), 15);
        assert_eq!(line.note_card_1.snippets[0].text, "Snippet 3");

        // Drop Card 1 -> transfers Card 2 snippets into a fresh active Card 1
        let old_id = line.note_card_1.id.clone();
        assert!(line.drop_card(&old_id));
        assert_eq!(line.falling_notes.len(), 1);
        assert_eq!(line.text_snippets.len(), 5);
        assert_ne!(line.note_card_1.id, old_id);
        assert!(!line.note_card_1.falling);
        assert_eq!(line.note_card_1.snippets.len(), 5);
        assert_eq!(line.note_card_2.snippets.len(), 0);

        // Drop new Card 1 -> all snippets gone, then hang new text recovers cleanly
        let c1_id = line.note_card_1.id.clone();
        assert!(line.drop_card(&c1_id));
        assert_eq!(line.text_snippets.len(), 0);
        assert_eq!(line.live_count(), 0);

        line.hang_text("Resurrected");
        assert_eq!(line.live_count(), 1);
        assert_eq!(line.note_card_1.snippets[0].text, "Resurrected");
    }

    #[test]
    fn screenshot_limit_and_mixed_ordering() {
        let mut line = LineState::default();
        line.hang_text("note A");
        let mut evicted_all = Vec::new();
        for i in 0..12 {
            let p = PathBuf::from(format!(r"C:\tmp\shot_{i}.png"));
            let (id, evicted) = line.hang_screenshot(p, dummy_thumb(), 136.0, 100.0);
            assert!(id.is_some());
            evicted_all.extend(evicted);
        }
        assert_eq!(line.screenshots.len(), 10);
        assert_eq!(
            evicted_all,
            vec![
                PathBuf::from(r"C:\tmp\shot_0.png"),
                PathBuf::from(r"C:\tmp\shot_1.png")
            ]
        );
        let cards = line.visible_cards();
        assert_eq!(cards.len(), 11);
        assert!(!cards[0].is_note());
        assert!(cards[10].is_note());
    }

    #[test]
    fn auto_clear_expires_stale_items_and_extends_on_copy_use() {
        let dir = std::env::temp_dir().join(format!(
            "clipline_state_expiry_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let p_expired = dir.join("expired.png");
        let p_copied = dir.join("copied.png");
        let p_drag = dir.join("drag.png");
        for p in [&p_expired, &p_copied, &p_drag] {
            std::fs::write(p, b"png").unwrap();
        }

        let now = 2_000_000_000.0;
        let h = 3600.0;
        let mut line = LineState::default();

        // Screenshots created 50h ago (past default 48h)
        line.screenshots.push(
            CardItem::new_screenshot(p_expired.clone(), dummy_thumb(), 136.0, 100.0)
                .with_last_used_time(now - 50.0 * h),
        );
        let s_copied = CardItem::new_screenshot(p_copied.clone(), dummy_thumb(), 136.0, 100.0)
            .with_last_used_time(now - 50.0 * h);
        let s_copied_id = s_copied.id.clone();
        line.screenshots.push(s_copied);

        let s_drag = CardItem::new_screenshot(p_drag.clone(), dummy_thumb(), 136.0, 100.0)
            .with_last_used_time(now - 50.0 * h);
        let s_drag_id = s_drag.id.clone();
        line.screenshots.push(s_drag);

        // Copy use on p_copied at (now - 10h) -> should survive 48h and 24h!
        assert!(line.touch_screenshot(&s_copied_id, now - 10.0 * h));
        // Currently being dragged -> protected while dragging
        line.dragging_id = Some(s_drag_id.clone());

        // Snippets created 60h ago
        let mut sn_old = TextSnippet::new("expired text".to_string(), Some(now - 60.0 * h), None);
        sn_old.last_used_time = now - 60.0 * h;
        let mut sn_copied = TextSnippet::new("copied text".to_string(), Some(now - 60.0 * h), None);
        sn_copied.last_used_time = now - 60.0 * h;
        let sn_copied_id = sn_copied.id.clone();
        let mut sn_batch = TextSnippet::new("batch text".to_string(), Some(now - 60.0 * h), None);
        sn_batch.last_used_time = now - 60.0 * h;
        let sn_batch_id = sn_batch.id.clone();

        line.text_snippets = vec![sn_old, sn_copied, sn_batch];
        line.sync_note_cards();

        assert!(line.touch_snippet(&sn_copied_id, now - 20.0 * h));
        assert!(line.touch_snippets(std::slice::from_ref(&sn_batch_id), now - 5.0 * h));

        // 0 = disabled -> purges nothing
        let res_off = line.purge_expired(now, 0);
        assert!(res_off.is_empty());

        // Default 48h -> purges p_expired and sn_old; keeps p_copied, p_drag (dragging), sn_copied, sn_batch
        let res_48 = line.purge_expired(now, 48);
        assert_eq!(res_48.removed_screenshots, vec![p_expired.clone()]);
        assert_eq!(res_48.removed_snippets, 1);
        assert_eq!(line.screenshots.len(), 2);
        assert_eq!(line.text_snippets.len(), 2);

        // Round-trip via StoredV2 preserves last_used_time
        line.dragging_id = None;
        let mut cfg = Config::load_from_file(dir.clone(), dir.join("settings.json"));
        line.save_to_config(&mut cfg);
        let reloaded_cfg = Config::load_from_file(dir.clone(), dir.join("settings.json"));
        let mut restored = LineState::default();
        restored.restore_from_config(&reloaded_cfg, |_| Some((dummy_thumb(), 136.0, 100.0)));
        assert_eq!(restored.text_snippets.len(), 2);
        assert!((restored.text_snippets[0].last_used_time - (now - 20.0 * h)).abs() < 1e-3);

        // 24h removes 50h-old drag shot (now not dragging) and keeps 20h-old sn_copied & 10h-old p_copied
        let res_24 = restored.purge_expired(now, 24);
        assert_eq!(res_24.removed_screenshots, vec![p_drag]);
        assert_eq!(res_24.removed_snippets, 0);

        // Custom 12h removes 20h-old sn_copied, keeps 10h-old p_copied and 5h-old sn_batch
        let res_12 = restored.purge_expired(now, 12);
        assert!(res_12.removed_screenshots.is_empty());
        assert_eq!(res_12.removed_snippets, 1);
        assert_eq!(restored.text_snippets[0].id, sn_batch_id);
        assert_eq!(restored.screenshots.len(), 1);
        assert_eq!(restored.screenshots[0].path.as_ref(), Some(&p_copied));

        // 7 days check at +6d keeps fresh item if used within 7d
        let mut fresh_line = LineState::default();
        fresh_line.hang_text("recent");
        assert!(fresh_line.purge_expired(now_unix_secs() + 10.0, 168).is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn memos_appear_leftmost_and_never_expire_or_clear_with_history() {
        let dir = std::env::temp_dir().join(format!("clipline_memo_state_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let shot_path = dir.join("shot.png");
        std::fs::write(&shot_path, b"png").unwrap();

        let now = 2_000_000_000.0;
        let mut line = LineState::default();
        line.hang_text("clipboard item");
        line.hang_screenshot(shot_path.clone(), dummy_thumb(), 136.0, 100.0);

        let memo_id = line.add_memo("长期便签\n☐ 待办 1".to_string(), 2);
        assert_eq!(line.memos.len(), 1);
        line.memos[0].created_time = now - 500.0 * 3600.0;
        line.memos[0].memo_updated_time = now - 500.0 * 3600.0;
        line.memos[0].last_used_time = now - 500.0 * 3600.0;

        // Visible cards must place memo leftmost ahead of screenshots and clipboard cards
        let cards = line.visible_cards();
        assert_eq!(cards.len(), 3);
        assert!(cards[0].is_memo());
        assert!(cards[1].is_screenshot());
        assert!(cards[2].is_note());

        // Expiring history at 48h or 24h must NEVER touch memos
        let _ = line.purge_expired(now + 100.0 * 3600.0, 48);
        assert_eq!(line.memos.len(), 1);
        assert_eq!(line.screenshots.len(), 0);
        assert_eq!(line.text_snippets.len(), 0);

        // Clearing all history must NEVER touch memos
        line.hang_text("clipboard item 2");
        line.hang_screenshot(shot_path, dummy_thumb(), 136.0, 100.0);
        assert_eq!(line.live_history_count(), 2);
        line.clear_all();
        assert_eq!(line.live_history_count(), 0);
        assert_eq!(line.memos.len(), 1);
        assert_eq!(line.live_count(), 1);

        // Toggling memo checklist updates content cleanly
        let toggled = line.toggle_memo_checklist_line(&memo_id, 1).unwrap();
        assert!(toggled.contains("☑ 待办 1"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
