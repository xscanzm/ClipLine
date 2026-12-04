use std::path::{Path, PathBuf};
use crate::config::{Config, SnippetRecord, StoredV2};
use crate::model::{now_unix_secs, CardItem, TextSnippet, ThumbBitmap};

pub const MAX_SCREENSHOTS: usize = 10;
pub const MAX_TEXT_SNIPPETS: usize = 20;
pub const PAGE_CAPACITY: usize = 10;

pub struct LineState {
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
    /// Screenshots (left) -> Note Card #1 -> Note Card #2 -> Falling Notes.
    pub fn visible_cards(&self) -> Vec<&CardItem> {
        let mut out = Vec::with_capacity(self.screenshots.len() + 2 + self.falling_notes.len());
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
        let mut out = Vec::with_capacity(self.screenshots.len() + 2 + self.falling_notes.len());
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

    pub fn live_count(&self) -> usize {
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
            existing.time = now_unix_secs();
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
        if let Some(existing) = self.screenshots.iter().find(|s| {
            !s.falling && s.path.as_ref().map(|p| normalize_path_key(p) == norm).unwrap_or(false)
        }) {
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
        let prev_s = self.screenshots.len();
        let prev_n = self.falling_notes.len();
        self.screenshots.retain(|s| !(s.falling && s.fall_progress >= 1.0));
        self.falling_notes.retain(|n| !(n.falling && n.fall_progress >= 1.0));
        self.screenshots.len() != prev_s || self.falling_notes.len() != prev_n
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
                s.nudge(2.5);
            }
        }
    }

    pub fn to_stored_v2(&self) -> StoredV2 {
        let screenshots = self
            .screenshots
            .iter()
            .filter(|s| !s.falling)
            .filter_map(|s| s.path.as_ref().map(|p| p.to_string_lossy().to_string()))
            .collect();
        let snippets = self
            .text_snippets
            .iter()
            .map(|s| SnippetRecord {
                id: s.id.clone(),
                text: s.text.clone(),
                time: s.time,
            })
            .collect();
        StoredV2 { screenshots, snippets }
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

        if let Some(sv2) = &cfg.data.stored_v2 {
            for p_str in &sv2.screenshots {
                if self.screenshots.len() >= self.max_screenshots {
                    break;
                }
                let p = PathBuf::from(p_str);
                if p.exists() {
                    if let Some((thumb, pw, ph)) = load_thumb(&p) {
                        self.screenshots.push(CardItem::new_screenshot(p, thumb, pw, ph));
                    }
                }
            }
            for rec in &sv2.snippets {
                if !rec.text.trim().is_empty() && self.text_snippets.len() < MAX_TEXT_SNIPPETS {
                    self.text_snippets.push(TextSnippet::new(
                        rec.text.clone(),
                        Some(rec.time),
                        Some(rec.id.clone()),
                    ));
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
                        self.screenshots.push(CardItem::new_screenshot(p, thumb, pw, ph));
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
}
