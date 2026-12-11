use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use crate::model::{calculate_card_size, now_unix_secs, toggle_checklist_line, Card, CardBody, MemoData, ShotData, TextSnippet, ThumbBitmap};
use crate::storage::{Config, DesktopRect, NotesStore, PinnedShotRecord, SnippetRecord, StoredV2};
use crate::sys::normalize_path_key;

pub const MAX_SCREENSHOTS: usize = 10;
pub const PAGE_CAPACITY: usize = 10;
pub const MAX_DISPLAY_SNIPPETS: usize = 20;
pub const MAX_STORED_SNIPPETS: usize = 60;
const UNDO_WINDOW_SECS: u64 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardFilter { All, Memo, Shot, Clip, Link }

#[derive(Debug, Default, PartialEq, Eq)]
pub struct PurgeResult { pub removed_screenshots: Vec<PathBuf>, pub removed_snippets: usize }
impl PurgeResult { pub fn is_empty(&self) -> bool { self.removed_screenshots.is_empty() && self.removed_snippets == 0 } }

#[derive(Debug)]
pub enum UndoPayload {
    Memo(Card),
    Shot { card: Card, recycle_path: Option<PathBuf> },
    Snippet { snippet: TextSnippet, index: usize },
    History { shots: Vec<Card>, snippets: Vec<TextSnippet>, recycle_paths: Vec<PathBuf> },
}

#[derive(Debug)]
pub struct UndoEntry { pub payload: UndoPayload, pub expires_at: Instant }

fn file_mtime_unix_secs(path: &Path, fallback: f64) -> f64 {
    std::fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs_f64().min(fallback)).unwrap_or(fallback)
}

fn card_matches(filter: CardFilter, q: &str, c: &Card) -> bool {
    if c.anim.falling { return true; }
    match &c.body {
        CardBody::Memo(m) => matches!(filter, CardFilter::All | CardFilter::Memo) && (q.is_empty() || m.content.to_ascii_lowercase().contains(q)),
        CardBody::Shot(s) => matches!(filter, CardFilter::All | CardFilter::Shot) && (q.is_empty()
            || s.path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.to_ascii_lowercase().contains(q))
            || s.ocr_text.as_deref().is_some_and(|t| t.to_ascii_lowercase().contains(q))),
        CardBody::ClipPage(_) => true,
    }
}

fn is_protected_shot(c: &Card) -> bool { c.as_shot().is_some_and(|d| d.starred || d.pinned_desktop) }

fn snapshot_clean_card(c: &Card) -> Card {
    let mut snap = c.clone();
    (snap.anim.falling, snap.anim.fall_progress) = (false, 0.0);
    if let Some(d) = snap.as_shot_mut() { d.selected_order = None; }
    snap
}

pub struct LineState {
    pub memos: Vec<Card>, pub screenshots: Vec<Card>, pub text_snippets: Vec<TextSnippet>,
    pub clip_1: Card, pub clip_2: Card, pub falling_clips: Vec<Card>, pub dragging_id: Option<String>,
    pub max_screenshots: usize, pub select_seq: u32, pub rope_impulse: f32, pub rope_vel: f32,
    pub search_query: String, pub filter: CardFilter, pub undo: Option<UndoEntry>, pub generation: u64,
}
impl Default for LineState { fn default() -> Self { Self::new(MAX_SCREENSHOTS) } }

impl LineState {
    pub fn new(max_screenshots: usize) -> Self {
        Self {
            memos: Vec::new(), screenshots: Vec::new(), text_snippets: Vec::new(),
            clip_1: Card::new_clip_page(0), clip_2: Card::new_clip_page(1), falling_clips: Vec::new(),
            dragging_id: None, max_screenshots: if max_screenshots == 0 { MAX_SCREENSHOTS } else { max_screenshots },
            select_seq: 0, rope_impulse: 0.0, rope_vel: 0.0, search_query: String::new(), filter: CardFilter::All, undo: None, generation: 1,
        }
    }
    pub fn bump_gen(&mut self) { self.generation = self.generation.wrapping_add(1); }
    pub fn nudge_rope(&mut self, impulse: f32) { self.rope_impulse = (self.rope_impulse + impulse).clamp(-10.0, 12.0); }
    pub fn is_filtering(&self) -> bool { !self.search_query.trim().is_empty() || self.filter != CardFilter::All }

    pub fn snippet_matches(&self, s: &TextSnippet) -> bool {
        let q = self.search_query.trim().to_ascii_lowercase();
        let kind_ok = match self.filter { CardFilter::All | CardFilter::Clip => true, CardFilter::Link => s.is_url, CardFilter::Memo | CardFilter::Shot => false };
        kind_ok && (q.is_empty() || s.text.to_ascii_lowercase().contains(&q))
    }
    pub fn display_snippets(&self) -> Vec<&TextSnippet> {
        if self.is_filtering() { self.text_snippets.iter().filter(|s| self.snippet_matches(s)).take(MAX_DISPLAY_SNIPPETS).collect() }
        else { self.text_snippets.iter().take(MAX_DISPLAY_SNIPPETS).collect() }
    }
    pub fn page_snippets(&self, page_idx: usize) -> Vec<&TextSnippet> {
        let all = self.display_snippets();
        let start = page_idx * PAGE_CAPACITY;
        if start >= all.len() { Vec::new() } else { all[start..(start + PAGE_CAPACITY).min(all.len())].to_vec() }
    }
    pub fn sync_clip_cards(&mut self) {
        let (c1, c2, v1, v2) = {
            let all = self.display_snippets();
            let c1 = all.len().min(PAGE_CAPACITY);
            let c2 = all.len().saturating_sub(PAGE_CAPACITY).min(PAGE_CAPACITY);
            (c1, c2, all[..c1].iter().map(|s| s.id.clone()).collect::<HashSet<_>>(), all[c1..c1 + c2].iter().map(|s| s.id.clone()).collect::<HashSet<_>>())
        };
        for (card, count, valid) in [(&mut self.clip_1, c1, v1), (&mut self.clip_2, c2, v2)] {
            if let Some(cp) = card.as_clip_mut() { if count > 0 { cp.selected_ids.retain(|id| valid.contains(id)); } else { cp.clear_selection(); } }
            card.sync_clip_height(count);
        }
        self.bump_gen();
    }
    pub fn visible_cards(&self) -> Vec<&Card> {
        let (q, disp_len) = (self.search_query.trim().to_ascii_lowercase(), self.display_snippets().len());
        let mut out: Vec<&Card> = self.memos.iter().chain(&self.screenshots).filter(|c| card_matches(self.filter, &q, c)).collect();
        if disp_len > 0 { out.push(&self.clip_1); }
        if disp_len > PAGE_CAPACITY { out.push(&self.clip_2); }
        out.extend(&self.falling_clips);
        out
    }
    pub fn visible_cards_mut(&mut self) -> Vec<&mut Card> {
        let (q, filter, disp_len) = (self.search_query.trim().to_ascii_lowercase(), self.filter, self.display_snippets().len());
        let mut out: Vec<&mut Card> = self.memos.iter_mut().chain(&mut self.screenshots).filter(|c| card_matches(filter, &q, c)).collect();
        if disp_len > 0 { out.push(&mut self.clip_1); }
        if disp_len > PAGE_CAPACITY { out.push(&mut self.clip_2); }
        out.extend(&mut self.falling_clips);
        out
    }
    pub fn live_history_count(&self) -> usize {
        let disp = self.text_snippets.len().min(MAX_DISPLAY_SNIPPETS);
        self.screenshots.iter().filter(|s| !s.anim.falling && !is_protected_shot(s)).count() + if disp == 0 { 0 } else if disp > PAGE_CAPACITY { 2 } else { 1 }
    }
    pub fn live_count(&self) -> usize {
        self.memos.iter().filter(|m| !m.anim.falling).count() + self.screenshots.iter().filter(|s| !s.anim.falling && is_protected_shot(s)).count() + self.live_history_count()
    }
    fn starred_shot_prefix_len(&self) -> usize {
        self.screenshots.iter().filter(|s| !s.anim.falling && s.as_shot().is_some_and(|d| d.starred)).count()
    }
    pub fn toggle_star_shot(&mut self, card_id: &str) -> Option<bool> {
        let idx = self.screenshots.iter().position(|s| s.id == card_id && !s.anim.falling)?;
        let mut card = self.screenshots.remove(idx);
        let starred = {
            let d = card.as_shot_mut()?;
            d.starred = !d.starred;
            d.starred
        };
        if !starred { card.last_used_time = now_unix_secs(); }
        card.anim.nudge(2.2);
        let dest = if starred { 0 } else { self.starred_shot_prefix_len().min(self.screenshots.len()) };
        self.screenshots.insert(dest, card);
        self.bump_gen();
        Some(starred)
    }
    pub fn find_card(&self, id: &str) -> Option<&Card> {
        self.memos.iter().chain(&self.screenshots).chain([&self.clip_1, &self.clip_2]).chain(&self.falling_clips).find(|c| c.id == id)
    }
    pub fn find_card_mut(&mut self, id: &str) -> Option<&mut Card> {
        if self.clip_1.id == id { return Some(&mut self.clip_1); }
        if self.clip_2.id == id { return Some(&mut self.clip_2); }
        self.memos.iter_mut().chain(&mut self.screenshots).chain(&mut self.falling_clips).find(|c| c.id == id)
    }

    pub fn hang_text(&mut self, text: &str) -> Option<String> {
        let cleaned = text.trim();
        if cleaned.is_empty() { return None; }
        if self.clip_1.anim.falling { self.clip_1 = Card::new_clip_page(0); }
        if self.clip_2.anim.falling { self.clip_2 = Card::new_clip_page(1); }
        if let Some(pos) = self.text_snippets.iter().position(|s| s.text == cleaned) {
            let mut ex = self.text_snippets.remove(pos);
            let now = now_unix_secs();
            (ex.time, ex.last_used_time) = (now, now);
            self.text_snippets.insert(0, ex);
        } else {
            self.text_snippets.insert(0, TextSnippet::new(cleaned.to_string(), None, None));
        }
        while self.text_snippets.len() > MAX_STORED_SNIPPETS {
            if let Some(i) = self.text_snippets.iter().rposition(|s| !s.pinned) { self.text_snippets.remove(i); } else { self.text_snippets.pop(); }
        }
        self.sync_clip_cards();
        self.clip_1.anim.nudge(3.0);
        self.nudge_rope(2.5);
        Some(self.clip_1.id.clone())
    }
    pub fn remove_snippet(&mut self, snippet_id: &str) -> Option<(usize, TextSnippet)> {
        let idx = self.text_snippets.iter().position(|s| s.id == snippet_id)?;
        let removed = self.text_snippets.remove(idx);
        self.sync_clip_cards();
        Some((idx, removed))
    }
    pub fn toggle_pin_snippet(&mut self, snippet_id: &str) -> Option<bool> {
        let s = self.text_snippets.iter_mut().find(|s| s.id == snippet_id)?;
        s.pinned = !s.pinned;
        let pinned = s.pinned;
        self.bump_gen();
        Some(pinned)
    }
    pub fn hang_screenshot(&mut self, path: PathBuf, thumb: ThumbBitmap, pw: f32, ph: f32, ow: u32, oh: u32) -> (Option<String>, Vec<PathBuf>) {
        let norm = normalize_path_key(&path);
        if let Some(ex) = self.screenshots.iter_mut().find(|s| !s.anim.falling && s.as_shot().is_some_and(|d| normalize_path_key(&d.path) == norm)) {
            ex.last_used_time = now_unix_secs();
            return (Some(ex.id.clone()), Vec::new());
        }
        let item = Card::new_screenshot(path, thumb, pw, ph, ow, oh);
        let id = item.id.clone();
        let insert_idx = self.starred_shot_prefix_len().min(self.screenshots.len());
        self.screenshots.insert(insert_idx, item);
        let mut evicted = Vec::new();
        while self.screenshots.iter().filter(|s| !s.anim.falling && !is_protected_shot(s)).count() > self.max_screenshots {
            let Some(rm_idx) = self.screenshots.iter().rposition(|s| !s.anim.falling && !is_protected_shot(s)) else { break };
            if let Some(d) = self.screenshots.remove(rm_idx).as_shot() { evicted.push(d.path.clone()); }
        }
        self.nudge_rope(3.5);
        self.bump_gen();
        (Some(id), evicted)
    }
    pub fn update_screenshot_thumb(&mut self, path: &Path, thumb: ThumbBitmap, pw: f32, ph: f32, ow: u32, oh: u32) -> bool {
        let norm = normalize_path_key(path);
        let mut updated = false;
        for s in &mut self.screenshots {
            if !s.anim.falling && s.as_shot().is_some_and(|d| normalize_path_key(&d.path) == norm) {
                (s.card_w, s.card_h) = calculate_card_size(pw, ph);
                if let Some(d) = s.as_shot_mut() {
                    (d.photo_w, d.photo_h, d.orig_w, d.orig_h) = (pw, ph, ow, oh);
                    d.thumb = Some(thumb.clone());
                    d.thumb_gen = d.thumb_gen.wrapping_add(1);
                }
                updated = true;
            }
        }
        if updated { self.bump_gen(); }
        updated
    }
    pub fn drop_card(&mut self, card_id: &str) -> Option<Card> {
        if card_id == self.clip_1.id || card_id == self.clip_2.id {
            let p1 = card_id == self.clip_1.id;
            if (p1 && self.text_snippets.is_empty()) || (!p1 && self.text_snippets.len() <= PAGE_CAPACITY) { return None; }
            let mut falling = std::mem::replace(if p1 { &mut self.clip_1 } else { &mut self.clip_2 }, Card::new_clip_page(usize::from(!p1)));
            (falling.anim.falling, falling.anim.fall_progress) = (true, 0.0);
            self.falling_clips.push(falling);
            let start = if p1 { 0 } else { PAGE_CAPACITY };
            self.text_snippets.drain(start..self.text_snippets.len().min(start + PAGE_CAPACITY));
            self.sync_clip_cards();
            self.nudge_rope(-2.0);
            return None;
        }
        let shot = self.screenshots.iter_mut().find(|s| s.id == card_id && !s.anim.falling)?;
        let snapshot = snapshot_clean_card(shot);
        (shot.anim.falling, shot.anim.fall_progress) = (true, 0.0);
        if let Some(d) = shot.as_shot_mut() { d.selected_order = None; }
        self.nudge_rope(-2.0);
        self.bump_gen();
        Some(snapshot)
    }

    fn memo_mut(&mut self, memo_id: &str) -> Option<&mut MemoData> {
        self.memos.iter_mut().find(|m| m.id == memo_id && !m.anim.falling).and_then(Card::as_memo_mut)
    }
    pub fn add_memo(&mut self, content: String, color_idx: u8) -> String {
        let mut card = Card::new_memo(content, color_idx);
        card.anim.nudge(2.0);
        let id = card.id.clone();
        self.memos.insert(0, card);
        self.nudge_rope(2.0); self.bump_gen();
        id
    }
    pub fn update_memo_content(&mut self, memo_id: &str, content: String) -> bool {
        let Some(m) = self.memos.iter_mut().find(|m| m.id == memo_id && !m.anim.falling) else { return false };
        m.update_memo_content(content); self.bump_gen(); true
    }
    pub fn set_memo_color(&mut self, id: &str, c: u8) -> bool { self.memo_mut(id).is_some_and(|d| { d.color_idx = c % 4; d.updated_time = now_unix_secs(); true }) }
    pub fn set_memo_pinned(&mut self, id: &str, p: bool) -> bool { self.memo_mut(id).is_some_and(|d| { d.pinned_desktop = p; d.updated_time = now_unix_secs(); true }) }
    pub fn set_memo_topmost(&mut self, id: &str, t: bool) -> bool { self.memo_mut(id).is_some_and(|d| { d.desktop_topmost = t; true }) }
    pub fn set_memo_desktop_rect(&mut self, id: &str, r: DesktopRect, dpi: u32) -> bool { self.memo_mut(id).is_some_and(|d| { (d.desktop_rect, d.desktop_dpi) = (Some(r), Some(dpi)); true }) }
    pub fn set_memo_shaded(&mut self, id: &str, s: bool) -> bool { self.memo_mut(id).is_some_and(|d| { d.shaded = s; true }) }
    pub fn set_memo_opacity(&mut self, id: &str, op: u8) -> bool { self.memo_mut(id).is_some_and(|d| { d.opacity = op.max(90); true }) }

    pub fn toggle_memo_checklist_line(&mut self, memo_id: &str, line_idx: usize) -> Option<String> {
        let m = self.memos.iter_mut().find(|m| m.id == memo_id && !m.anim.falling)?;
        let updated = toggle_checklist_line(&m.as_memo()?.content, line_idx)?;
        m.update_memo_content(updated.clone()); m.anim.nudge(1.8); self.bump_gen();
        Some(updated)
    }
    pub fn remove_memo_immediately(&mut self, memo_id: &str) -> bool {
        let prev = self.memos.len();
        self.memos.retain(|m| m.id != memo_id);
        let chg = self.memos.len() != prev;
        if chg { self.bump_gen(); }
        chg
    }
    pub fn drop_memo(&mut self, memo_id: &str) -> Option<Card> {
        let m = self.memos.iter_mut().find(|m| m.id == memo_id && !m.anim.falling)?;
        let snap = snapshot_clean_card(m);
        (m.anim.falling, m.anim.fall_progress) = (true, 0.0);
        self.nudge_rope(-2.0); self.bump_gen();
        Some(snap)
    }

    pub fn push_undo(&mut self, payload: UndoPayload) -> Vec<PathBuf> {
        let sup = self.flush_all_undo();
        self.undo = Some(UndoEntry { payload, expires_at: Instant::now() + Duration::from_secs(UNDO_WINDOW_SECS) });
        sup
    }
    pub fn flush_expired_undo(&mut self, now: Instant) -> Vec<PathBuf> {
        if self.undo.as_ref().is_some_and(|u| now >= u.expires_at) { self.flush_all_undo() } else { Vec::new() }
    }
    pub fn flush_all_undo(&mut self) -> Vec<PathBuf> {
        match self.undo.take().map(|u| u.payload) {
            Some(UndoPayload::Shot { recycle_path, .. }) => recycle_path.into_iter().collect(),
            Some(UndoPayload::History { recycle_paths, .. }) => recycle_paths,
            _ => Vec::new(),
        }
    }
    pub fn restore_undo(&mut self) -> bool {
        let Some(entry) = self.undo.take() else { return false };
        match entry.payload {
            UndoPayload::Memo(mut c) => { (c.anim.falling, c.anim.fall_progress) = (false, 0.0); c.anim.nudge(4.0); self.memos.retain(|m| m.id != c.id); self.memos.insert(0, c); }
            UndoPayload::Shot { mut card, .. } => {
                (card.anim.falling, card.anim.fall_progress) = (false, 0.0); card.anim.nudge(4.0);
                self.screenshots.retain(|s| s.id != card.id);
                let idx = if card.as_shot().is_some_and(|d| d.starred) { 0 } else { self.starred_shot_prefix_len().min(self.screenshots.len()) };
                self.screenshots.insert(idx, card);
            }
            UndoPayload::Snippet { snippet, index } => { self.text_snippets.insert(index.min(self.text_snippets.len()), snippet); self.sync_clip_cards(); self.clip_1.anim.nudge(3.0); }
            UndoPayload::History { shots, snippets, .. } => {
                for mut s in shots { (s.anim.falling, s.anim.fall_progress) = (false, 0.0); if !self.screenshots.iter().any(|x| x.id == s.id) { self.screenshots.push(s); } }
                if !snippets.is_empty() { self.text_snippets = snippets; self.sync_clip_cards(); }
            }
        }
        self.nudge_rope(3.0); self.bump_gen(); true
    }

    pub fn clear_history(&mut self) -> (Vec<Card>, Vec<TextSnippet>) {
        let mut old_shots = Vec::new();
        for s in self.screenshots.iter_mut().filter(|s| !s.anim.falling && !is_protected_shot(s)) {
            old_shots.push(snapshot_clean_card(s));
            (s.anim.falling, s.anim.fall_progress) = (true, 0.0);
            if let Some(d) = s.as_shot_mut() { d.selected_order = None; }
        }
        let old_snips = std::mem::take(&mut self.text_snippets);
        (self.clip_1, self.clip_2) = (Card::new_clip_page(0), Card::new_clip_page(1));
        self.falling_clips.clear(); self.nudge_rope(-3.0); self.bump_gen();
        (old_shots, old_snips)
    }
    pub fn prune_missing_screenshots(&mut self) -> bool {
        let prev = self.screenshots.len();
        self.screenshots.retain(|s| s.anim.falling || s.as_shot().is_some_and(|d| d.path.exists()));
        let chg = self.screenshots.len() != prev;
        if chg { self.bump_gen(); }
        chg
    }

    pub fn update_physics(&mut self, dt: f32, now: f64) -> bool {
        let mut active = false;
        if self.rope_impulse.abs() > 0.01 || self.rope_vel.abs() > 0.01 {
            active = true;
            self.rope_vel += (-70.0 * self.rope_impulse - 7.5 * self.rope_vel) * dt;
            self.rope_impulse += self.rope_vel * dt;
            if self.rope_impulse.abs() < 0.01 && self.rope_vel.abs() < 0.01 { (self.rope_impulse, self.rope_vel) = (0.0, 0.0); }
        }
        let (c1, c2) = (self.page_snippets(0).len(), self.page_snippets(1).len());
        for card in self.visible_cards_mut() {
            let plen = match &card.body { CardBody::ClipPage(p) if p.page_index == 0 => c1, CardBody::ClipPage(_) => c2, _ => 0 };
            active |= card.update_physics(dt, now, plen);
        }
        let counts = (self.memos.len(), self.screenshots.len(), self.falling_clips.len());
        for vec in [&mut self.memos, &mut self.screenshots, &mut self.falling_clips] { vec.retain(|c| !(c.anim.falling && c.anim.fall_progress >= 1.0)); }
        if counts != (self.memos.len(), self.screenshots.len(), self.falling_clips.len()) { self.bump_gen(); active = true; }
        active
    }

    pub fn toggle_screenshot_select(&mut self, card_id: &str) -> bool {
        let Some(shot) = self.screenshots.iter_mut().find(|s| s.id == card_id && !s.anim.falling) else { return false };
        let seq = self.select_seq.wrapping_add(1).max(1);
        let Some(d) = shot.as_shot_mut() else { return false };
        if d.selected_order.is_some() { d.selected_order = None; } else { self.select_seq = seq; d.selected_order = Some(seq); }
        true
    }
    fn selected_shots_sorted(&self) -> Vec<(u32, &Card, &ShotData)> {
        let mut v: Vec<_> = self.screenshots.iter().filter(|s| !s.anim.falling).filter_map(|s| s.as_shot().and_then(|d| d.selected_order.map(|o| (o, s, d)))).collect();
        v.sort_by_key(|(o, ..)| *o);
        v
    }
    pub fn selected_screenshot_paths_ordered(&self) -> Vec<PathBuf> {
        self.selected_shots_sorted().into_iter().filter(|(_, _, d)| d.path.exists()).map(|(_, _, d)| d.path.clone()).collect()
    }
    pub fn selected_screenshot_order_map(&self) -> BTreeMap<String, usize> {
        self.selected_shots_sorted().into_iter().enumerate().map(|(i, (_, s, _))| (s.id.clone(), i + 1)).collect()
    }
    pub fn get_selected_screenshot_count(&self) -> usize { self.screenshots.iter().filter(|s| !s.anim.falling && s.as_shot().is_some_and(|d| d.selected_order.is_some())).count() }
    pub fn has_any_selection(&self) -> bool {
        self.get_selected_screenshot_count() > 0 || [&self.clip_1, &self.clip_2].iter().any(|c| c.as_clip().is_some_and(|d| !d.selected_ids.is_empty()))
    }
    pub fn clear_all_selections(&mut self) {
        for s in &mut self.screenshots { if let Some(d) = s.as_shot_mut() { d.selected_order = None; } }
        for c in [&mut self.clip_1, &mut self.clip_2] { if let Some(d) = c.as_clip_mut() { d.clear_selection(); } }
    }
    pub fn clear_selected_screenshots(&mut self, copied_now: f64) {
        for s in self.screenshots.iter_mut().filter(|s| !s.anim.falling && s.as_shot().is_some_and(|d| d.selected_order.is_some())) {
            if let Some(d) = s.as_shot_mut() { d.selected_order = None; }
            (s.anim.copied_time, s.last_used_time) = (copied_now, copied_now);
            s.anim.nudge(2.5);
        }
    }
    pub fn touch_snippets(&mut self, snippet_ids: &[&str], now: f64) -> bool {
        if snippet_ids.is_empty() { return false; }
        let set: HashSet<&str> = snippet_ids.iter().copied().collect();
        let mut changed = false;
        for s in self.text_snippets.iter_mut().filter(|s| set.contains(s.id.as_str())) { s.last_used_time = now; changed = true; }
        changed
    }
    pub fn touch_screenshot(&mut self, card_id: &str, now: f64) -> bool {
        self.screenshots.iter_mut().find(|s| s.id == card_id && !s.anim.falling).is_some_and(|s| { s.last_used_time = now; true })
    }
    pub fn purge_expired(&mut self, now: f64, retention_hours: u32) -> PurgeResult {
        if retention_hours == 0 { return PurgeResult::default(); }
        let (max_age, drag_id) = (retention_hours as f64 * 3600.0, self.dragging_id.clone());
        let (mut removed_screenshots, mut kept) = (Vec::new(), Vec::with_capacity(self.screenshots.len()));
        for s in self.screenshots.drain(..) {
            if s.anim.falling || drag_id.as_deref() == Some(s.id.as_str()) || is_protected_shot(&s) || (now - s.last_used_time) < max_age { kept.push(s); }
            else if let Some(d) = s.as_shot() { removed_screenshots.push(d.path.clone()); }
        }
        self.screenshots = kept;
        let prev = self.text_snippets.len();
        self.text_snippets.retain(|s| s.pinned || (now - s.last_used_time) < max_age);
        let removed_snippets = prev - self.text_snippets.len();
        if removed_snippets > 0 || !removed_screenshots.is_empty() { self.sync_clip_cards(); }
        PurgeResult { removed_screenshots, removed_snippets }
    }

    pub fn to_notes_store(&self) -> NotesStore { NotesStore { version: 1, memos: self.memos.iter().filter(|m| !m.anim.falling).filter_map(Card::to_memo_record).collect() } }
    pub fn restore_memos_from_store(&mut self, store: &NotesStore) { self.memos = store.memos.iter().map(Card::from_memo_record).collect(); self.bump_gen(); }

    pub fn to_stored_v2(&self, pinned_shots: Vec<PinnedShotRecord>) -> StoredV2 {
        let (mut screenshot_last_used, mut starred_shots, mut ocr_cache) = (BTreeMap::new(), Vec::new(), BTreeMap::new());
        let screenshots = self.screenshots.iter().filter(|s| !s.anim.falling).filter_map(|s| {
            let d = s.as_shot()?;
            let key = normalize_path_key(&d.path);
            screenshot_last_used.insert(key.clone(), s.last_used_time);
            if d.starred { starred_shots.push(key.clone()); }
            if let Some(txt) = &d.ocr_text { ocr_cache.insert(key, txt.clone()); }
            Some(d.path.to_string_lossy().to_string())
        }).collect();
        let snippets = self.text_snippets.iter().map(|s| SnippetRecord { id: s.id.clone(), text: s.text.clone(), time: s.time, last_used_time: Some(s.last_used_time), pinned: s.pinned }).collect();
        StoredV2 { screenshots, snippets, screenshot_last_used, pinned_shots, starred_shots, ocr_cache }
    }
    pub fn save_to_config(&self, cfg: &mut Config, pinned_shots: Vec<PinnedShotRecord>) { cfg.data.stored_v2 = Some(self.to_stored_v2(pinned_shots)); cfg.save(); }

    pub fn restore_from_config<F>(&mut self, cfg: &Config, mut load_thumb: F) -> Vec<PinnedShotRecord>
    where F: FnMut(&Path) -> Option<(ThumbBitmap, f32, f32, u32, u32)>,
    {
        self.max_screenshots = if cfg.data.max_screenshots == 0 { MAX_SCREENSHOTS } else { cfg.data.max_screenshots };
        self.screenshots.clear(); self.text_snippets.clear();
        let now = now_unix_secs();
        let (raw_shots, sv2_opt) = match &cfg.data.stored_v2 { Some(s) => (&s.screenshots, Some(s)), None => (&cfg.data.stored_items, None) };
        let restored_pinned = sv2_opt.map(|s| s.pinned_shots.clone()).unwrap_or_default();
        let pinned_keys: HashSet<String> = restored_pinned.iter().map(|p| normalize_path_key(Path::new(&p.path))).collect();
        let starred_keys: HashSet<String> = sv2_opt.map(|s| s.starred_shots.iter().map(|p| normalize_path_key(Path::new(p))).collect()).unwrap_or_default();
        let mut temp_count = 0usize;
        for p_str in raw_shots {
            let p = PathBuf::from(p_str);
            let key = normalize_path_key(&p);
            let is_starred = starred_keys.contains(&key) || sv2_opt.is_some_and(|s| s.starred_shots.iter().any(|r| r == p_str));
            let is_pinned = pinned_keys.contains(&key);
            if !is_starred && !is_pinned && temp_count >= self.max_screenshots { continue; }
            if let Some((thumb, pw, ph, ow, oh)) = p.exists().then(|| load_thumb(&p)).flatten() {
                let last_used = sv2_opt.and_then(|s| s.screenshot_last_used.get(&key).or_else(|| s.screenshot_last_used.get(p_str)).copied()).unwrap_or_else(|| file_mtime_unix_secs(&p, now));
                let mut card = Card::new_screenshot(p, thumb, pw, ph, ow, oh).with_last_used_time(last_used);
                if let Some(d) = card.as_shot_mut() {
                    if let Some(sv2) = sv2_opt { d.ocr_text = sv2.ocr_cache.get(&key).cloned(); }
                    (d.pinned_desktop, d.starred) = (is_pinned, is_starred);
                }
                if !is_starred && !is_pinned { temp_count += 1; }
                self.screenshots.push(card);
            }
        }
        self.screenshots.sort_by_key(|c| !c.as_shot().is_some_and(|d| d.starred));
        if let Some(sv2) = sv2_opt {
            self.text_snippets.extend(sv2.snippets.iter().filter(|r| !r.text.trim().is_empty()).take(MAX_STORED_SNIPPETS)
                .map(|r| TextSnippet::new(r.text.clone(), Some(r.time), Some(r.id.clone())).with_last_used(r.last_used_time).with_pinned(r.pinned)));
        }
        self.sync_clip_cards();
        restored_pinned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_thumb() -> ThumbBitmap {
        ThumbBitmap { width: 100, height: 80, bgra: vec![255; 100 * 80 * 4] }
    }

    #[test]
    fn clip_cards_capacity_dedup_and_drop_recovery() {
        let mut line = LineState::default();
        for i in 1..=15 { line.hang_text(&format!("Snippet {i}")); }
        assert_eq!(line.text_snippets.len(), 15);
        assert_eq!(line.visible_cards().len(), 2);
        assert_eq!(line.page_snippets(0).len(), 10);
        assert_eq!(line.page_snippets(1).len(), 5);
        assert_eq!(line.page_snippets(0)[0].text, "Snippet 15");

        line.hang_text("Snippet 3");
        assert_eq!(line.page_snippets(0)[0].text, "Snippet 3");

        let old_id = line.clip_1.id.clone();
        line.drop_card(&old_id);
        assert_eq!(line.text_snippets.len(), 5);
        assert_ne!(line.clip_1.id, old_id);

        let c1_id = line.clip_1.id.clone();
        line.drop_card(&c1_id);
        assert_eq!(line.live_count(), 0);
        line.hang_text("Resurrected");
        assert_eq!(line.live_count(), 1);
    }

    #[test]
    fn ordered_screenshot_selection_and_undo_restore() {
        let dir = std::env::temp_dir().join(format!("clipline_ord_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (p1, p2, p3) = (dir.join("1.png"), dir.join("2.png"), dir.join("3.png"));
        for p in [&p1, &p2, &p3] { std::fs::write(p, b"x").unwrap(); }
        let mut line = LineState::default();
        let (id1, _) = line.hang_screenshot(p1.clone(), dummy_thumb(), 136.0, 100.0, 1920, 1080);
        let (id2, _) = line.hang_screenshot(p2.clone(), dummy_thumb(), 136.0, 100.0, 1920, 1080);
        let (id3, _) = line.hang_screenshot(p3.clone(), dummy_thumb(), 136.0, 100.0, 1920, 1080);
        line.toggle_screenshot_select(id1.as_ref().unwrap());
        line.toggle_screenshot_select(id3.as_ref().unwrap());
        line.toggle_screenshot_select(id2.as_ref().unwrap());
        assert_eq!(line.selected_screenshot_paths_ordered(), vec![p1.clone(), p3, p2]);

        let dropped = line.drop_card(id1.as_ref().unwrap()).unwrap();
        line.push_undo(UndoPayload::Shot { card: dropped, recycle_path: Some(p1) });
        assert!(line.restore_undo());
        assert_eq!(line.screenshots.len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_clear_pinned_and_memos_preserved() {
        let dir = std::env::temp_dir().join(format!("clipline_expiry2_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p_old = dir.join("old.png");
        std::fs::write(&p_old, b"png").unwrap();

        let now = 2_000_000_000.0;
        let mut line = LineState::default();
        line.screenshots.push(Card::new_screenshot(p_old.clone(), dummy_thumb(), 136.0, 100.0, 100, 100).with_last_used_time(now - 60.0 * 3600.0));
        let mut snip_pinned = TextSnippet::new("keep me".into(), Some(now - 90.0 * 3600.0), None);
        snip_pinned.pinned = true;
        let mut snip_old = TextSnippet::new("drop me".into(), Some(now - 90.0 * 3600.0), None);
        snip_old.last_used_time = now - 90.0 * 3600.0;
        line.text_snippets = vec![snip_pinned, snip_old];
        line.sync_clip_cards();
        line.add_memo("长期\n☐ 1".into(), 0);

        let res = line.purge_expired(now, 48);
        assert_eq!(res.removed_screenshots, vec![p_old]);
        assert_eq!(res.removed_snippets, 1);
        assert_eq!((line.text_snippets.len(), line.memos.len()), (1, 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn starred_shot_survives_capacity_eviction_auto_clear_clear_history_and_roundtrips() {
        let dir = std::env::temp_dir().join(format!("clipline_starshot_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let star_p = dir.join("starred_keep.png");
        std::fs::write(&star_p, b"keep").unwrap();

        let mut line = LineState::new(2);
        let star_id = line.hang_screenshot(star_p.clone(), dummy_thumb(), 136.0, 92.0, 800, 600).0.unwrap();
        assert_eq!(line.toggle_star_shot(&star_id), Some(true));
        line.screenshots[0].last_used_time = 100.0;

        for i in 0..4 {
            let p = dir.join(format!("temp_{i}.png"));
            std::fs::write(&p, b"tmp").unwrap();
            let (_, evicted) = line.hang_screenshot(p, dummy_thumb(), 136.0, 92.0, 800, 600);
            assert!(!evicted.contains(&star_p), "capacity eviction must never touch starred shot");
        }
        assert!(line.screenshots.iter().any(|s| s.id == star_id && s.as_shot().is_some_and(|d| d.starred)));
        assert_eq!(line.screenshots[0].id, star_id);

        let exp = line.purge_expired(1_000_000.0, 1);
        assert!(!exp.removed_screenshots.contains(&star_p));
        assert!(line.screenshots.iter().any(|s| s.id == star_id));

        let (cleared_shots, _) = line.clear_history();
        assert!(!cleared_shots.iter().any(|c| c.id == star_id));
        assert_eq!(line.live_history_count(), 0);
        assert_eq!(line.live_count(), 1);

        let mut cfg = Config::load_from_file(dir.clone(), dir.join("settings.json"));
        line.save_to_config(&mut cfg, Vec::new());
        let mut restored = LineState::new(2);
        restored.restore_from_config(&cfg, |_| Some((dummy_thumb(), 136.0, 92.0, 800, 600)));
        assert_eq!(restored.screenshots.len(), 1);
        assert!(restored.screenshots[0].as_shot().is_some_and(|d| d.starred && d.path == star_p));

        assert!(restored.drop_card(&restored.screenshots[0].id.clone()).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
