use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::DataExchange::{AddClipboardFormatListener, RemoveClipboardFormatListener};
use windows::Win32::System::Ole::{IDropTarget, RegisterDragDrop, RevokeDragDrop};
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL};
use windows::Win32::UI::Shell::{Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, DispatchMessageW, GetCursorPos,
    GetMessageW, KillTimer, LoadIconW, PostQuitMessage, RegisterWindowMessageW, SetTimer,
    TranslateMessage, HICON, IDC_ARROW, IDI_APPLICATION, MB_ICONINFORMATION, MB_OK, MSG, WM_APP,
    WM_CLIPBOARDUPDATE, WM_CLOSE, WM_CONTEXTMENU, WM_CREATE, WM_DISPLAYCHANGE, WM_ENDSESSION, WM_HOTKEY,
    WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_QUERYENDSESSION, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER,
};

use crate::float_win::{self, FloatWinManager};
use crate::i18n::{format_auto_clear_label, t};
use crate::imaging::{self, OcrError, StitchDir};
use crate::model::now_unix_secs;
use crate::panel::{
    clamp_panel_scroll, confirm_and_delete_memo, ensure_anim_running, memo_card_popup_anchor,
    register_and_create_panel, render_and_present, reveal_panel, set_hover_timer_interval,
    sync_selection_hotkeys, toggle_panel, PanelState, ID_TIMER_STARTUP_PEEK,
};
use crate::render::Renderer;
use crate::state::{CardFilter, LineState, UndoPayload};
use crate::storage::{get_inbox_dir, load_json_with_backup, parse_hotkey, Config, NotesStore, ThemeMode, MAX_AUTO_CLEAR_HOURS};
use crate::sys::{is_in_inbox, normalize_path_key, open_file, open_for_markup, open_url, play_pop, play_tink, play_trash, recycle_files_async, reveal_in_explorer, save_to_desktop};
use crate::toast::{self, ToastKind, ToastState};
use crate::transfer::{self, ClipboardSnapshot, DropPayload, PanelDropTarget, WM_APP_DROP_FILES, WM_APP_DROP_TEXT};
use crate::watcher::{WatcherHandle, WorkerBridge, WorkerEvent, WM_APP_WORKER_EVENT};
use crate::win::{
    apply_peek_protection, fill_wide_buf, get_userdata, msg_box, prompt_custom_auto_clear_hours,
    register_class, set_capture_excluded, stash_create_userdata, system_uses_dark_theme,
    MenuBuilder,
};

pub const HOTKEY_TOGGLE: i32 = 1001;
pub const HOTKEY_COPY_SEL: i32 = 1002;
pub const HOTKEY_ESC_SEL: i32 = 1003;
pub const HOTKEY_NEW_MEMO: i32 = 1004;
pub const HOTKEY_SEARCH: i32 = 1005;
pub const HOTKEY_UNDO_SEL: i32 = 1006;

pub const WM_APP_ACTIVATE: u32 = WM_APP + 2;
pub const WM_APP_OPEN_MENU: u32 = WM_APP + 3;
pub const WM_APP_QUIT: u32 = WM_APP + 4;
pub const ID_TIMER_AUTO_CLEAR: usize = 2001;
pub const ID_TIMER_RETRY_QUEUE: usize = 2002;
pub const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
const TRAY_UID: u32 = 1;
static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);

#[derive(Default)]
pub struct DirtyFlags { pub clamp_scroll: bool, pub render: bool, pub anim: bool, pub hotkeys: bool, pub save_state: bool, pub save_notes: bool }
impl DirtyFlags { fn ui_all() -> Self { Self { clamp_scroll: true, render: true, anim: true, hotkeys: true, ..Default::default() } } }

pub enum SideEffect {
    OpenMemo { memo_id: String, anchor: Option<POINT> },
    CloseMemo(String), SyncMemo(String), ConfirmDeleteMemo(String),
    TogglePinShotWindow(PathBuf), OpenQuickLook(String), OpenSearch,
    OpenUrl(String), OpenFile(PathBuf), EditImage(PathBuf), RevealInExplorer(PathBuf),
    ShowToast(ToastKind, u32), DismissToast, Recycle(Vec<PathBuf>),
}
impl SideEffect {
    pub fn run(self, core_cell: &RefCell<AppCore>) {
        match self {
            SideEffect::OpenMemo { memo_id, anchor } => float_win::open_or_focus_memo_window(core_cell, &memo_id, anchor),
            SideEffect::CloseMemo(id) => float_win::close_memo_window(core_cell, &id),
            SideEffect::SyncMemo(id) => float_win::sync_open_memo_window(core_cell, &id),
            SideEffect::ConfirmDeleteMemo(id) => confirm_and_delete_memo(core_cell, &id),
            SideEffect::TogglePinShotWindow(path) => float_win::open_pinned_shot_window(core_cell, path, None),
            SideEffect::OpenQuickLook(id) => float_win::open_quicklook_window(core_cell, &id),
            SideEffect::OpenSearch => float_win::open_search_window(core_cell),
            SideEffect::OpenUrl(u) => open_url(&u),
            SideEffect::OpenFile(p) => open_file(&p),
            SideEffect::EditImage(p) => if open_for_markup(&p) { if let Ok(c) = core_cell.try_borrow() { if let Some(w) = &c.worker { w.watch_markup(p); } } },
            SideEffect::RevealInExplorer(p) => reveal_in_explorer(&p),
            SideEffect::ShowToast(kind, ms) => mut_core(core_cell, |c| toast::show_toast(c, kind, ms)),
            SideEffect::DismissToast => mut_core(core_cell, toast::dismiss_toast),
            SideEffect::Recycle(paths) => if let Ok(c) = core_cell.try_borrow() { c.recycle_paths(paths); },
        }
    }
}

fn push_undo_toast(state: &mut LineState, se: &mut Vec<SideEffect>, label: &str, payload: UndoPayload) {
    let sup = state.push_undo(payload);
    if !sup.is_empty() { se.push(SideEffect::Recycle(sup)); }
    se.push(SideEffect::ShowToast(ToastKind::Undo { label: label.to_string() }, 4500));
}

pub enum Action {
    NewMemo { anchor: Option<POINT> }, ToggleMemoCheckbox { memo_id: String, line_idx: usize },
    ToggleMemoPin(String), SetMemoColor { memo_id: String, color_idx: u8 },
    SetMemoTopmost { memo_id: String, topmost: bool },
    SetMemoDesktopRect { memo_id: String, rect: crate::storage::DesktopRect, dpi: u32 },
    SetMemoDesktopPin { memo_id: String, pinned: bool, rect: Option<(crate::storage::DesktopRect, u32)> },
    CopyMemo(String), CopySnippet { snippet_id: String, card_id: String, row_idx: usize }, CopySelectedSnippets(String),
    RemoveSnippet(String), TogglePinSnippet(String), PinSnippetToMemo(String),
    SetClipMultiSelect { card_id: String, enable: bool }, SelectAllClipSnippets(String), ClearClipSelection(String),
    ToggleSelectSnippet { card_id: String, row_idx: usize, range: bool }, ClearAllSnippets,
    CopyShot(String), CopyShotByPath(PathBuf), CopySelectedShots, StitchSelected(StitchDir),
    OcrShot { card_id: String, path: PathBuf }, ToggleShotSelect(String), RangeSelectShot(String),
    TogglePinShot(String), ToggleStarShot(String), SaveShotToDesktop(String), OpenQuickLook(String), MarkupCard(String),
    DiscardCard { card_id: String, force_memo: bool }, TrashExternalShot(String), ClearAllHistory,
    ClearAllSelections, ClearSelectionsAndSyncHotkeys, RestoreUndo, ScrollPanel(f32),
    ToggleOrOpenSearch, SetSearchQuery(String), SetFilter(CardFilter), CopyFirstSearchMatch, SavePinnedShotsState,
}

#[derive(Default, Clone, Copy)]
pub struct LaunchOpts {
    pub no_tray: bool,
    pub managed_by_hub: bool,
}

pub struct AppCore {
    pub config: Config,
    pub inbox_mode_flag: Arc<AtomicBool>, pub watch_pictures_flag: Arc<AtomicBool>, pub watch_desktop_flag: Arc<AtomicBool>,
    pub state: LineState, pub renderer: Renderer, pub panel: PanelState, pub toast: ToastState,
    pub msg_hwnd: HWND, pub tray_icon: HICON, pub last_self_seq: u32,
    pub worker: Option<WorkerBridge>, pub watcher: Option<WatcherHandle>,
    pub drop_queue: Arc<Mutex<Vec<DropPayload>>>, pub memo_wins: FloatWinManager,
    pub pending_clip: AtomicBool, pub pending_worker: AtomicBool, pub quitting: bool, pub system_dark: bool,
    pub no_tray: bool, pub managed_by_hub: bool,
}

impl AppCore {
    pub fn is_dark_theme(&self) -> bool {
        match self.config.data.theme { ThemeMode::Auto => self.system_dark, ThemeMode::Light => false, ThemeMode::Dark => true }
    }
    pub fn save_state(&mut self) { self.state.save_to_config(&mut self.config, self.memo_wins.collect_pinned_shots()); }
    pub fn save_notes(&self) { crate::storage::atomic_write_json(&self.config.notes_file(), &self.state.to_notes_store()); }
    pub fn copy_text_feedback(&mut self, txt: &str) {
        if let Some(seq) = transfer::copy_text(self.msg_hwnd, txt) { self.last_self_seq = seq; }
        play_tink(self.config.data.sound_on);
    }
    pub fn refresh_panel(&mut self, clamp: bool) {
        if clamp { clamp_panel_scroll(self); }
        if self.panel.is_revealed { render_and_present(self); ensure_anim_running(&mut self.panel); }
    }
    pub fn recycle_paths(&self, paths: Vec<PathBuf>) {
        if paths.is_empty() { return; }
        if let Some(w) = &self.worker { w.recycle_files(paths); } else { recycle_files_async(paths); }
    }
    pub fn purge_expired_history(&mut self) -> bool {
        let res = self.state.purge_expired(now_unix_secs(), self.config.data.auto_clear_hours);
        if res.is_empty() { return false; }
        let inbox = get_inbox_dir();
        self.recycle_paths(res.removed_screenshots.into_iter().filter(|p| is_in_inbox(p, &inbox) && p.exists()).collect());
        self.save_state(); sync_selection_hotkeys(self);
        true
    }
    pub fn set_auto_clear_hours(&mut self, hours: u32) {
        self.config.data.auto_clear_hours = hours.min(MAX_AUTO_CLEAR_HOURS);
        self.config.save();
        self.purge_expired_history();
        self.refresh_panel(true);
    }

    pub fn dispatch(&mut self, action: Action) -> (DirtyFlags, Vec<SideEffect>) {
        let (mut d, mut se) = (DirtyFlags::default(), Vec::new());
        let (is_zh, sound_on) = (self.config.is_zh(), self.config.data.sound_on);
        match action {
            Action::NewMemo { anchor } => {
                let id = self.state.add_memo(String::new(), (self.state.memos.len() % 4) as u8);
                (self.panel.target_scroll_x, self.panel.scroll_x) = (0.0, 0.0);
                (d.save_notes, d.render, d.anim) = (true, true, true);
                se.push(SideEffect::OpenMemo { memo_id: id.clone(), anchor: anchor.or_else(|| memo_card_popup_anchor(self, &id)) });
            }
            Action::ToggleMemoCheckbox { memo_id, line_idx } => if self.state.toggle_memo_checklist_line(&memo_id, line_idx).is_some() {
                play_tink(sound_on); (d.save_notes, d.render, d.anim) = (true, true, true); se.push(SideEffect::SyncMemo(memo_id));
            },
            Action::ToggleMemoPin(memo_id) => {
                let next = !self.state.memos.iter().find(|m| m.id == memo_id && !m.anim.falling).and_then(|m| m.as_memo()).is_some_and(|m| m.pinned_desktop);
                if self.state.set_memo_pinned(&memo_id, next) {
                    if next { play_tink(sound_on); } else { play_pop(sound_on); }
                    (d.save_notes, d.render, d.anim) = (true, true, true);
                    se.push(if next { SideEffect::OpenMemo { anchor: memo_card_popup_anchor(self, &memo_id), memo_id } } else { SideEffect::CloseMemo(memo_id) });
                }
            }
            Action::SetMemoColor { memo_id, color_idx } => if self.state.set_memo_color(&memo_id, color_idx) { (d.save_notes, d.render) = (true, true); se.push(SideEffect::SyncMemo(memo_id)); },
            Action::SetMemoTopmost { memo_id, topmost } => d.save_notes = self.state.set_memo_topmost(&memo_id, topmost),
            Action::SetMemoDesktopRect { memo_id, rect, dpi } => d.save_notes = self.state.set_memo_desktop_rect(&memo_id, rect, dpi),
            Action::SetMemoDesktopPin { memo_id, pinned, rect } => if self.state.set_memo_pinned(&memo_id, pinned) {
                if let Some((r, dpi)) = rect { self.state.set_memo_desktop_rect(&memo_id, r, dpi); }
                if pinned { play_tink(sound_on); } else { play_pop(sound_on); }
                (d.save_notes, d.render, d.anim) = (true, true, true);
            },
            Action::CopyMemo(memo_id) => if let Some(txt) = self.state.memos.iter().find(|m| m.id == memo_id && !m.anim.falling).and_then(|m| m.as_memo()).map(|m| m.content.clone()).filter(|t| !t.trim().is_empty()) {
                self.copy_text_feedback(&txt);
                let now = now_unix_secs();
                if let Some(m) = self.state.memos.iter_mut().find(|m| m.id == memo_id) { m.anim.copied_time = now; m.anim.nudge(2.5); }
                (d.render, d.anim) = (true, true);
            },
            Action::CopySnippet { snippet_id, card_id, row_idx } => if let Some(txt) = self.state.text_snippets.iter().find(|s| s.id == snippet_id).map(|s| s.text.clone()) {
                self.copy_text_feedback(&txt);
                let now = now_unix_secs();
                self.state.touch_snippets(&[snippet_id.as_str()], now);
                if let Some(card) = self.state.find_card_mut(&card_id) {
                    if let Some(cl) = card.as_clip_mut() { (cl.copied_row, cl.copied_row_time) = (Some(row_idx), now); }
                    card.anim.nudge(2.5);
                }
                (d.save_state, d.render, d.anim) = (true, true, true);
            },
            Action::CopySelectedSnippets(card_id) => {
                let (page, sel_ids) = self.state.find_card(&card_id).and_then(|c| c.as_clip()).map(|d| (d.page_index, d.selected_ids.clone())).unwrap_or_default();
                let picked: Vec<(String, String)> = self.state.page_snippets(page).into_iter().filter(|s| sel_ids.contains(&s.id)).map(|s| (s.id.clone(), s.text.clone())).collect();
                if !picked.is_empty() {
                    let combined = picked.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join("\n");
                    self.copy_text_feedback(&combined);
                    let now = now_unix_secs();
                    let ids: Vec<&str> = picked.iter().map(|(id, _)| id.as_str()).collect();
                    self.state.touch_snippets(&ids, now);
                    if let Some(c) = self.state.find_card_mut(&card_id) {
                        if let Some(cl) = c.as_clip_mut() { cl.clear_selection(); (cl.copied_row, cl.copied_row_time) = (Some(0), now); }
                        c.anim.nudge(2.5);
                    }
                    d = DirtyFlags { save_state: true, ..DirtyFlags::ui_all() };
                }
            }
            Action::RemoveSnippet(sid) => if let Some((index, snippet)) = self.state.remove_snippet(&sid) {
                push_undo_toast(&mut self.state, &mut se, t(is_zh, "已删除剪贴文本", "Deleted snippet"), UndoPayload::Snippet { snippet, index });
                d = DirtyFlags { save_state: true, ..DirtyFlags::ui_all() };
            },
            Action::TogglePinSnippet(sid) => if self.state.toggle_pin_snippet(&sid).is_some() { play_tink(sound_on); (d.save_state, d.render) = (true, true); },
            Action::PinSnippetToMemo(sid) => if let Some(txt) = self.state.text_snippets.iter().find(|s| s.id == sid).map(|s| s.text.clone()) {
                self.state.add_memo(txt, (self.state.memos.len() % 4) as u8);
                play_tink(sound_on);
                (self.panel.target_scroll_x, self.panel.scroll_x) = (0.0, 0.0);
                d = DirtyFlags { save_notes: true, ..DirtyFlags::ui_all() };
            },
            Action::SetClipMultiSelect { card_id, enable } => {
                if let Some(c) = self.state.find_card_mut(&card_id).and_then(|c| c.as_clip_mut()) { c.multi_select = enable; }
                d.render = true;
            }
            Action::SelectAllClipSnippets(card_id) => {
                let page = self.state.find_card(&card_id).and_then(|c| c.as_clip()).map(|d| d.page_index).unwrap_or(0);
                let ids: Vec<String> = self.state.page_snippets(page).into_iter().map(|s| s.id.clone()).collect();
                if let Some(c) = self.state.find_card_mut(&card_id).and_then(|c| c.as_clip_mut()) { c.selected_ids = ids.into_iter().collect(); }
                (d.render, d.hotkeys) = (true, true);
            }
            Action::ClearClipSelection(card_id) => {
                if let Some(c) = self.state.find_card_mut(&card_id).and_then(|c| c.as_clip_mut()) { c.clear_selection(); }
                (d.render, d.hotkeys) = (true, true);
            }
            Action::ToggleSelectSnippet { card_id, row_idx, range } => {
                let page = self.state.find_card(&card_id).and_then(|c| c.as_clip()).map(|d| d.page_index).unwrap_or(0);
                let snips: Vec<String> = self.state.page_snippets(page).into_iter().map(|s| s.id.clone()).collect();
                if let Some(cl) = self.state.find_card_mut(&card_id).and_then(|c| c.as_clip_mut()) {
                    if range {
                        let prev = cl.last_selected_row.unwrap_or(row_idx);
                        for id in snips.iter().take(prev.max(row_idx).min(snips.len().saturating_sub(1)) + 1).skip(prev.min(row_idx)) { cl.selected_ids.insert(id.clone()); }
                    } else if let Some(id) = snips.get(row_idx) {
                        if !cl.selected_ids.remove(id) { cl.selected_ids.insert(id.clone()); }
                    }
                    cl.last_selected_row = Some(row_idx);
                }
                (d.render, d.hotkeys) = (true, true);
            }
            Action::ClearAllSnippets => {
                let old_snips = std::mem::take(&mut self.state.text_snippets);
                self.state.sync_clip_cards();
                if !old_snips.is_empty() {
                    push_undo_toast(&mut self.state, &mut se, t(is_zh, "已清空剪贴文本", "Cleared clipboard text"), UndoPayload::History { shots: Vec::new(), snippets: old_snips, recycle_paths: Vec::new() });
                }
                d = DirtyFlags { save_state: true, ..DirtyFlags::ui_all() };
            }
            Action::CopyShot(cid) => if let (Some(w), Some(p)) = (&self.worker, self.state.find_card(&cid).and_then(|c| c.as_shot()).map(|s| s.path.clone()).filter(|p| p.exists())) { w.prepare_single_copy(cid, p); },
            Action::CopyShotByPath(path) => if let (Some(w), true) = (&self.worker, path.exists()) { w.prepare_single_copy(String::new(), path); },
            Action::CopySelectedShots => { let p = self.state.selected_screenshot_paths_ordered(); if let (Some(w), false) = (&self.worker, p.is_empty()) { w.prepare_multi_copy(p); } }
            Action::StitchSelected(dir) => { let p = self.state.selected_screenshot_paths_ordered(); if let (Some(w), false) = (&self.worker, p.is_empty()) { w.request_stitch(p, dir); } }
            Action::OcrShot { card_id, path } => if let (Some(w), true) = (&self.worker, path.exists()) { w.request_ocr(card_id, path); },
            Action::ToggleShotSelect(cid) => if self.state.toggle_screenshot_select(&cid) { (d.render, d.hotkeys) = (true, true); },
            Action::RangeSelectShot(cid) => if let Some(curr) = self.state.screenshots.iter().position(|s| s.id == cid) {
                let start = self.state.screenshots.iter().rposition(|s| s.as_shot().and_then(|d| d.selected_order).is_some()).unwrap_or(0);
                let ids: Vec<String> = self.state.screenshots[start.min(curr)..=start.max(curr)].iter().filter(|s| !s.anim.falling).map(|s| s.id.clone()).collect();
                for id in ids { if self.state.find_card(&id).and_then(|c| c.as_shot()).and_then(|s| s.selected_order).is_none() { self.state.toggle_screenshot_select(&id); } }
                (d.render, d.hotkeys) = (true, true);
            },
            Action::TogglePinShot(cid) => if let Some(s) = self.state.find_card_mut(&cid).and_then(|c| c.as_shot_mut()).filter(|s| s.path.exists()) {
                s.pinned_desktop = !s.pinned_desktop; play_tink(sound_on); (d.render, d.save_state) = (true, true);
                se.push(SideEffect::TogglePinShotWindow(s.path.clone()));
            },
            Action::ToggleStarShot(cid) => if let Some(on) = self.state.toggle_star_shot(&cid) {
                if on { play_tink(sound_on); } else { play_pop(sound_on); }
                d = DirtyFlags { save_state: true, render: true, anim: true, ..Default::default() };
            },
            Action::SaveShotToDesktop(cid) => if self.state.find_card(&cid).and_then(|c| c.as_shot()).is_some_and(|s| save_to_desktop(&s.path).is_some()) {
                self.state.drop_card(&cid); d = DirtyFlags { save_state: true, ..DirtyFlags::ui_all() };
            },
            Action::OpenQuickLook(cid) => se.push(SideEffect::OpenQuickLook(cid)),
            Action::MarkupCard(cid) => if let Some(card) = self.state.find_card(&cid) {
                if let Some(clip) = card.as_clip() {
                    if let Some(first) = self.state.page_snippets(clip.page_index).first().filter(|f| f.is_url) { se.push(SideEffect::OpenUrl(first.text.clone())); }
                } else if let Some(shot) = card.as_shot().filter(|s| s.path.exists()) { se.push(SideEffect::EditImage(shot.path.clone())); }
            },
            Action::DiscardCard { card_id, force_memo } => {
                let kind = self.state.find_card(&card_id).map(|c| (c.is_memo(), c.is_clip()));
                if kind == Some((true, false)) {
                    let empty = self.state.find_card(&card_id).and_then(|c| c.as_memo()).is_none_or(|m| m.content.trim().is_empty());
                    if empty || force_memo {
                        if let Some(snap) = self.state.drop_memo(&card_id) {
                            play_pop(sound_on);
                            if !empty { push_undo_toast(&mut self.state, &mut se, t(is_zh, "已删除便签", "Deleted note"), UndoPayload::Memo(snap)); }
                            d = DirtyFlags { save_notes: true, ..DirtyFlags::ui_all() };
                        }
                    } else { se.push(SideEffect::ConfirmDeleteMemo(card_id)); }
                } else if let Some(snap) = kind.and_then(|_| self.state.drop_card(&card_id)) {
                    if kind == Some((false, true)) { play_pop(sound_on); } else {
                        let rp = snap.as_shot().map(|s| s.path.clone()).filter(|p| is_in_inbox(p, &get_inbox_dir()) && p.exists());
                        if rp.is_some() { play_trash(sound_on); } else { play_pop(sound_on); }
                        let lbl = t(is_zh, if rp.is_some() { "已删除截图" } else { "已取下截图" }, if rp.is_some() { "Deleted shot" } else { "Removed shot" });
                        push_undo_toast(&mut self.state, &mut se, lbl, UndoPayload::Shot { card: snap, recycle_path: rp });
                    }
                    d = DirtyFlags { save_state: true, ..DirtyFlags::ui_all() };
                }
            }
            Action::TrashExternalShot(card_id) => if let Some(snap) = self.state.drop_card(&card_id) {
                let rp = snap.as_shot().map(|s| s.path.clone()).filter(|p| p.exists());
                play_trash(sound_on);
                push_undo_toast(&mut self.state, &mut se, t(is_zh, "已移至回收站", "Moved to Trash"), UndoPayload::Shot { card: snap, recycle_path: rp });
                d = DirtyFlags { save_state: true, ..DirtyFlags::ui_all() };
            },
            Action::ClearAllHistory => {
                let inbox = get_inbox_dir();
                let protected: std::collections::HashSet<String> = self.state.screenshots.iter()
                    .filter(|s| !s.anim.falling).filter_map(|s| s.as_shot())
                    .filter(|d| d.starred || d.pinned_desktop)
                    .map(|d| normalize_path_key(&d.path)).collect();
                let (mut seen, mut to_recycle) = (std::collections::HashSet::new(), Vec::new());
                for p in self.state.screenshots.iter().filter(|s| !s.anim.falling).filter_map(|s| s.as_shot())
                    .filter(|d| !d.starred && !d.pinned_desktop).map(|d| d.path.clone())
                    .filter(|p| is_in_inbox(p, &inbox) && p.exists())
                    .chain(std::fs::read_dir(&inbox).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file() && transfer::is_image_path(p)))
                {
                    let key = normalize_path_key(&p);
                    if !protected.contains(&key) && seen.insert(key) { to_recycle.push(p); }
                }
                let (shots, snippets) = self.state.clear_history();
                if !shots.is_empty() || !snippets.is_empty() || !to_recycle.is_empty() {
                    play_pop(sound_on);
                    push_undo_toast(&mut self.state, &mut se, t(is_zh, "已清空历史记录", "Cleared history"), UndoPayload::History { shots, snippets, recycle_paths: to_recycle });
                    d = DirtyFlags { save_state: true, ..DirtyFlags::ui_all() };
                }
            }
            Action::ClearAllSelections => { self.state.clear_all_selections(); (d.render, d.hotkeys) = (true, true); }
            Action::ClearSelectionsAndSyncHotkeys => {
                if self.state.has_any_selection() { self.state.clear_all_selections(); d.render = self.panel.is_revealed; }
                d.hotkeys = true;
            }
            Action::RestoreUndo => if self.state.restore_undo() {
                play_tink(sound_on); se.push(SideEffect::DismissToast);
                d = DirtyFlags { save_state: true, save_notes: true, ..DirtyFlags::ui_all() };
            },
            Action::ScrollPanel(delta) => { self.panel.target_scroll_x += delta; (d.clamp_scroll, d.anim) = (true, true); }
            Action::ToggleOrOpenSearch => if self.state.is_filtering() && self.memo_wins.search_hwnd.is_none() {
                self.state.search_query.clear(); self.state.filter = CardFilter::All; self.state.sync_clip_cards(); d = DirtyFlags::ui_all();
            } else { se.push(SideEffect::OpenSearch); },
            Action::SetSearchQuery(q) => { self.state.search_query = q; self.state.sync_clip_cards(); (self.panel.target_scroll_x, self.panel.scroll_x) = (0.0, 0.0); d = DirtyFlags::ui_all(); }
            Action::SetFilter(f) => { self.state.filter = f; self.state.sync_clip_cards(); (self.panel.target_scroll_x, self.panel.scroll_x) = (0.0, 0.0); d = DirtyFlags::ui_all(); }
            Action::CopyFirstSearchMatch => if let Some(txt) = self.state.display_snippets().first().map(|s| s.text.clone()).or_else(|| self.state.visible_cards().into_iter().find_map(|c| c.as_memo().map(|m| m.content.clone()))) {
                self.copy_text_feedback(&txt);
            },
            Action::SavePinnedShotsState => d.save_state = true,
        }
        (d, se)
    }
}

pub fn run_action(core_cell: &RefCell<AppCore>, action: Action) {
    let effects = {
        let Ok(mut core) = core_cell.try_borrow_mut() else { return };
        let (dirty, effects) = core.dispatch(action);
        if dirty.clamp_scroll { clamp_panel_scroll(&mut core); }
        if dirty.save_notes { core.save_notes(); }
        if dirty.save_state { core.save_state(); }
        if dirty.render && core.panel.is_revealed { render_and_present(&mut core); }
        if dirty.anim { ensure_anim_running(&mut core.panel); }
        if dirty.hotkeys { sync_selection_hotkeys(&mut core); }
        effects
    };
    for eff in effects { eff.run(core_cell); }
}

pub fn run_application(opts: LaunchOpts) -> windows::core::Result<()> {
    let config = Config::load_default();
    let (inbox_flag, pics_flag, desk_flag) = (Arc::new(AtomicBool::new(config.data.inbox_mode)), Arc::new(AtomicBool::new(config.data.watch_pictures)), Arc::new(AtomicBool::new(config.data.watch_desktop)));
    let mut state = LineState::new(config.data.max_screenshots);
    let pinned_shots = state.restore_from_config(&config, imaging::load_thumbnail_from_file);
    state.restore_memos_from_store(&load_json_with_backup::<NotesStore>(&config.notes_file()));

    let core_ptr = Box::into_raw(Box::new(RefCell::new(AppCore {
        config, inbox_mode_flag: inbox_flag.clone(), watch_pictures_flag: pics_flag.clone(), watch_desktop_flag: desk_flag.clone(),
        state, renderer: Renderer::new()?, panel: PanelState::new(), toast: ToastState::new(),
        msg_hwnd: HWND::default(), tray_icon: HICON::default(), last_self_seq: transfer::current_sequence_number(),
        worker: None, watcher: None, drop_queue: Arc::new(Mutex::new(Vec::new())), memo_wins: FloatWinManager::default(),
        pending_clip: AtomicBool::new(false), pending_worker: AtomicBool::new(false), quitting: false, system_dark: system_uses_dark_theme(),
        no_tray: opts.no_tray, managed_by_hub: opts.managed_by_hub,
    })));
    struct CoreCleanup(*mut RefCell<AppCore>);
    impl Drop for CoreCleanup { fn drop(&mut self) { if !self.0.is_null() { unsafe { drop(Box::from_raw(self.0)); } } } }
    let mut cleanup = CoreCleanup(core_ptr);

    unsafe {
        TASKBAR_CREATED_MSG.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
        let msg_class = w!("ClipLineMsgClass");
        let hinst = register_class(msg_class, Some(msg_wnd_proc), IDC_ARROW, Default::default(), false)?;
        let msg_hwnd = CreateWindowExW(Default::default(), msg_class, w!("ClipLineMsg"), Default::default(), 0, 0, 0, 0, None, None, hinst, Some(core_ptr as *const _))?;
        let (panel_hwnd, toast_hwnd) = (register_and_create_panel(core_ptr)?, toast::register_and_create_toast(core_ptr)?);
        let init_excl = (*core_ptr).try_borrow().is_ok_and(|c| c.config.data.exclude_capture);
        apply_peek_protection(panel_hwnd);
        apply_peek_protection(toast_hwnd);
        set_capture_excluded(panel_hwnd, init_excl);
        set_capture_excluded(toast_hwnd, init_excl);
        let drop_target: IDropTarget = PanelDropTarget { msg_hwnd, queue: (*core_ptr).try_borrow().expect("startup").drop_queue.clone() }.into();
        let _ = RegisterDragDrop(panel_hwnd, &drop_target);
        #[allow(clippy::manual_dangling_ptr)]
        let tray_icon = LoadIconW(hinst, PCWSTR(1usize as *const u16)).or_else(|_| LoadIconW(None, IDI_APPLICATION)).unwrap_or_default();
        {
            let mut core = (&*core_ptr).try_borrow_mut().expect("startup unborrowed");
            (core.msg_hwnd, core.panel.hwnd, core.toast.hwnd, core.tray_icon) = (msg_hwnd, panel_hwnd, toast_hwnd, tray_icon);
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            core.panel.place_on_monitor(pt);
            let watcher = WatcherHandle::start(msg_hwnd, pics_flag, desk_flag, inbox_flag);
            core.worker = Some(watcher.bridge.clone());
            core.watcher = Some(watcher);
            core.purge_expired_history();
            let (mods, vk) = parse_hotkey(&core.config.data.hotkey).unwrap_or((MOD_CONTROL | MOD_ALT, 0x54));
            let _ = (RegisterHotKey(msg_hwnd, HOTKEY_TOGGLE, mods, vk), RegisterHotKey(msg_hwnd, HOTKEY_NEW_MEMO, MOD_CONTROL | MOD_ALT, 0x4E), RegisterHotKey(msg_hwnd, HOTKEY_SEARCH, MOD_CONTROL | MOD_ALT, 0x46));
            let _ = AddClipboardFormatListener(msg_hwnd);
            set_hover_timer_interval(&mut core.panel, 250);
            SetTimer(msg_hwnd, ID_TIMER_AUTO_CLEAR, 5 * 60 * 1000, None);
            if core.state.live_count() > 0 { SetTimer(panel_hwnd, ID_TIMER_STARTUP_PEEK, 600, None); }
        }
        if !opts.no_tray {
            add_tray_icon(msg_hwnd, tray_icon);
        }
        float_win::restore_pinned_desktop_windows(&*core_ptr, pinned_shots);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 { let _ = TranslateMessage(&msg); DispatchMessageW(&msg); }
        let _ = RevokeDragDrop(panel_hwnd);
        let mut final_core = Box::from_raw(cleanup.0).into_inner();
        cleanup.0 = std::ptr::null_mut();
        if let Some(mut w) = final_core.watcher.take() { w.shutdown(); }
        if !final_core.tray_icon.is_invalid() { let _ = DestroyIcon(final_core.tray_icon); }
    }
    Ok(())
}

unsafe fn add_tray_icon(msg_hwnd: HWND, tray_icon: HICON) {
    let mut nid = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: msg_hwnd, uID: TRAY_UID, uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP, uCallbackMessage: WM_TRAY_CALLBACK, hIcon: tray_icon, ..Default::default() };
    fill_wide_buf(&mut nid.szTip, "ClipLine · 桌贴");
    let _ = Shell_NotifyIconW(NIM_ADD, &nid);
}

fn handle_clipboard_update(core: &mut AppCore) {
    if !core.config.data.watch_clipboard { return; }
    let seq = transfer::current_sequence_number();
    if seq != 0 && seq == core.last_self_seq { return; }
    match transfer::read_clipboard(core.msg_hwnd) {
        ClipboardSnapshot::PngBytes(b) => if let Some(w) = &core.worker { w.send_clipboard_png(b); },
        ClipboardSnapshot::DibBytes(b) => if let Some(w) = &core.worker { w.send_clipboard_dib(b); },
        ClipboardSnapshot::ImageFiles(f) => if let Some(w) = &core.worker { w.load_clipboard_files(f); },
        ClipboardSnapshot::Text(text) => {
            if !core.worker.as_ref().is_some_and(|w| w.check_and_mark_text_hash(&text)) && core.state.hang_text(&text).is_some() {
                core.save_state(); play_tink(core.config.data.sound_on);
                if core.panel.is_revealed { core.refresh_panel(true); }
                else {
                    core.toast.place_on_cursor_monitor();
                    if !crate::sys::is_fullscreen_active(core.panel.hwnd, core.toast.mon.monitor) { toast::show_toast(core, ToastKind::Saved(text), 1500); }
                }
            }
        }
        ClipboardSnapshot::IgnoredSensitive | ClipboardSnapshot::Empty => {}
    }
}

fn finish_shot_copy(core: &mut AppCore, paths: &[PathBuf], png: Option<&[u8]>, dib: Option<&[u8]>, card_id: Option<&str>) {
    if let Some(seq) = transfer::copy_screenshots_to_clipboard(core.msg_hwnd, paths, png, dib) { core.last_self_seq = seq; }
    play_tink(core.config.data.sound_on);
    let now = now_unix_secs();
    match card_id {
        Some("") => return,
        Some(cid) => { core.state.touch_screenshot(cid, now); if let Some(c) = core.state.find_card_mut(cid) { c.anim.copied_time = now; c.anim.nudge(3.0); } }
        None => core.state.clear_selected_screenshots(now),
    }
    core.save_state(); core.refresh_panel(false);
    if core.panel.is_revealed { sync_selection_hotkeys(core); }
}

fn handle_worker_events(core: &mut AppCore) {
    let Some(events) = core.worker.as_ref().map(|w| w.drain_events()) else { return };
    let is_zh = core.config.is_zh();
    for ev in events {
        match ev {
            WorkerEvent::NewScreenshot { path, thumb, photo_w, photo_h, orig_w, orig_h } => {
                let (hung_id, evicted) = core.state.hang_screenshot(path, thumb, photo_w, photo_h, orig_w, orig_h);
                let inbox = get_inbox_dir();
                core.recycle_paths(evicted.into_iter().filter(|p| is_in_inbox(p, &inbox) && p.exists()).collect());
                if hung_id.is_some() { core.save_state(); play_tink(core.config.data.sound_on); reveal_panel(core, false, 3.5); }
            }
            WorkerEvent::ThumbReloaded { path, thumb, photo_w, photo_h, orig_w, orig_h } => {
                if core.state.update_screenshot_thumb(&path, thumb, photo_w, photo_h, orig_w, orig_h) && core.panel.is_revealed { render_and_present(core); }
            }
            WorkerEvent::StitchFinished { temp_png_path, png_bytes, dib_bytes } => finish_shot_copy(core, std::slice::from_ref(&temp_png_path), Some(&png_bytes), Some(&dib_bytes), None),
            WorkerEvent::ScreenshotCopyReady { card_id, path, png_bytes, dib_bytes } => finish_shot_copy(core, std::slice::from_ref(&path), png_bytes.as_deref(), dib_bytes.as_deref(), Some(&card_id)),
            WorkerEvent::MultiScreenshotCopyReady { paths, png_bytes, dib_bytes } => finish_shot_copy(core, &paths, png_bytes.as_deref(), dib_bytes.as_deref(), None),
            WorkerEvent::OcrFinished { card_id, path, result } => match result {
                Ok(txt) => {
                    core.copy_text_feedback(&txt);
                    let key = normalize_path_key(&path);
                    if let Some(shot) = core.state.find_card_mut(&card_id).and_then(|c| c.as_shot_mut()) { shot.ocr_text = Some(txt.clone()); }
                    else if let Some(shot) = core.state.screenshots.iter_mut().filter_map(|c| c.as_shot_mut()).find(|s| normalize_path_key(&s.path) == key) { shot.ocr_text = Some(txt.clone()); }
                    core.save_state();
                    toast::show_toast(core, ToastKind::Info { title: t(is_zh, "OCR 已复制", "OCR Copied").into(), detail: txt, is_error: false }, 2600);
                }
                Err(OcrError::NoLanguagePack) => toast::show_toast(core, ToastKind::Info { title: t(is_zh, "未安装 OCR 语言包", "No OCR Language").into(), detail: t(is_zh, "请在 Windows 设置中添加中文/英文语音/OCR语言包", "Add OCR language in Windows Settings").into(), is_error: true }, 3200),
                Err(_) => toast::show_toast(core, ToastKind::Info { title: t(is_zh, "未识别到文字", "No text found").into(), detail: String::new(), is_error: true }, 2000),
            },
        }
    }
}

fn mut_core(cell: &RefCell<AppCore>, f: impl FnOnce(&mut AppCore)) { if let Ok(mut c) = cell.try_borrow_mut() { f(&mut c); } }

fn show_tray_menu(core_cell: &RefCell<AppCore>, msg_hwnd: HWND) {
    #[derive(Clone, Copy)] enum BoolFlag { Inbox, WatchClip, WatchPics, WatchDesk, Sound, Glass, ExcludeCapture }
    enum TrayAct { NewMemo, Toggle, Search, ClearAll, Startup, ToggleBool(BoolFlag), ClearHours(u32), CustomClear, Theme(ThemeMode), Lang(&'static str), OpenInbox, CopyContact, About, Quit }
    let Ok((is_zh, rev, has_items, startup, inbox, w_clip, w_pics, w_desk, sound, glass, excl_cap, clear_h, theme, no_tray, managed_by_hub)) = core_cell.try_borrow().map(|c| (
        c.config.is_zh(), c.panel.is_revealed, c.state.live_history_count() > 0, c.config.is_launch_at_login(),
        c.config.data.inbox_mode, c.config.data.watch_clipboard, c.config.data.watch_pictures,
        c.config.data.watch_desktop, c.config.data.sound_on, c.config.data.glass, c.config.data.exclude_capture,
        c.config.data.auto_clear_hours, c.config.data.theme, c.no_tray, c.managed_by_hub,
    )) else { return };

    let clear_lbl = format_auto_clear_label(clear_h, is_zh);
    let is_custom = !matches!(clear_h, 0 | 24 | 48 | 168);
    let custom_lbl = if is_custom { if is_zh { format!("自定义（{clear_lbl}）...") } else { format!("Custom ({clear_lbl})...") } } else { t(is_zh, "自定义...", "Custom...").into() };
    let clear_sub = MenuBuilder::new()
        .checked(t(is_zh, "24 小时", "24 hours"), clear_h == 24, TrayAct::ClearHours(24))
        .checked(t(is_zh, "48 小时（默认）", "48 hours (Default)"), clear_h == 48, TrayAct::ClearHours(48))
        .checked(t(is_zh, "7 天", "7 days"), clear_h == 168, TrayAct::ClearHours(168))
        .checked(custom_lbl, is_custom, TrayAct::CustomClear).sep()
        .checked(t(is_zh, "不自动清除", "Never (Off)"), clear_h == 0, TrayAct::ClearHours(0)).sep()
        .disabled(t(is_zh, "截图与文本通用 · 复制使用自动顺延", "Shots & text · Copy resets timer"));
    let theme_sub = MenuBuilder::new()
        .checked(t(is_zh, "跟随系统", "Auto"), theme == ThemeMode::Auto, TrayAct::Theme(ThemeMode::Auto))
        .checked(t(is_zh, "浅色", "Light"), theme == ThemeMode::Light, TrayAct::Theme(ThemeMode::Light))
        .checked(t(is_zh, "深色", "Dark"), theme == ThemeMode::Dark, TrayAct::Theme(ThemeMode::Dark));
    let lang_sub = MenuBuilder::new().checked("简体中文", is_zh, TrayAct::Lang("zh")).checked("English", !is_zh, TrayAct::Lang("en"));

    let mut pt = POINT::default();
    unsafe { let _ = GetCursorPos(&mut pt); }
    let mut menu = MenuBuilder::new()
        .disabled("ClipLine (桌贴) v3.0").sep()
        .item(if rev { t(is_zh, "隐藏桌贴\tCtrl+Alt+T", "Hide line\tCtrl+Alt+T") } else { t(is_zh, "显示桌贴\tCtrl+Alt+T", "Show line\tCtrl+Alt+T") }, TrayAct::Toggle)
        .item(t(is_zh, "新建便签\tCtrl+Alt+N", "New sticky note\tCtrl+Alt+N"), TrayAct::NewMemo)
        .item(t(is_zh, "全局搜索\tCtrl+Alt+F", "Quick search\tCtrl+Alt+F"), TrayAct::Search)
        .enabled_if(t(is_zh, "清空截图与剪贴历史", "Clear shots & clipboard history"), has_items, TrayAct::ClearAll).sep();
    menu = if managed_by_hub {
        menu.disabled(t(is_zh, "开机自动启动（由总控管理）", "Open at login (Managed by Hub)"))
    } else {
        menu.checked(t(is_zh, "开机自动启动", "Open at login"), startup, TrayAct::Startup)
    };
    let chosen = menu
        .checked(t(is_zh, "接管系统截图 (保存并跳过桌面)", "Handle screenshots"), inbox, TrayAct::ToggleBool(BoolFlag::Inbox))
        .checked(t(is_zh, "自动收录剪贴板 (截图与文本)", "Watch clipboard"), w_clip, TrayAct::ToggleBool(BoolFlag::WatchClip))
        .checked(t(is_zh, "监听系统截图目录 (Pictures)", "Watch Pictures\\Screenshots"), w_pics, TrayAct::ToggleBool(BoolFlag::WatchPics))
        .checked(t(is_zh, "监听桌面图片 (Desktop)", "Watch Desktop images"), w_desk, TrayAct::ToggleBool(BoolFlag::WatchDesk))
        .checked(t(is_zh, "音效提示", "Sounds"), sound, TrayAct::ToggleBool(BoolFlag::Sound))
        .checked(t(is_zh, "原生毛玻璃背景", "Native glass backdrop"), glass, TrayAct::ToggleBool(BoolFlag::Glass))
        .checked(t(is_zh, "录屏/截图时隐藏", "Hide from capture"), excl_cap, TrayAct::ToggleBool(BoolFlag::ExcludeCapture))
        .submenu(if is_zh { format!("自动清除历史（{clear_lbl}）") } else { format!("Auto-clear ({clear_lbl})") }, clear_sub)
        .submenu(t(is_zh, "外观主题", "Theme"), theme_sub)
        .submenu(t(is_zh, "语言 / Language", "Language"), lang_sub)
        .item(t(is_zh, "打开截图收纳箱...", "Open screenshots folder..."), TrayAct::OpenInbox).sep()
        .disabled(t(is_zh, "作者：周一", "Author: 周一"))
        .item(t(is_zh, "微信 & 小红书：xscanzm（点击复制）", "WeChat & RED: xscanzm (Click to copy)"), TrayAct::CopyContact)
        .item(t(is_zh, "关于 ClipLine...", "About ClipLine..."), TrayAct::About).sep()
        .item(t(is_zh, "退出 ClipLine", "Quit ClipLine"), TrayAct::Quit)
        .track(msg_hwnd, pt);

    match chosen {
        Some(TrayAct::NewMemo) => run_action(core_cell, Action::NewMemo { anchor: None }),
        Some(TrayAct::Toggle) => mut_core(core_cell, toggle_panel),
        Some(TrayAct::Search) => { mut_core(core_cell, |c| reveal_panel(c, true, 0.0)); float_win::open_search_window(core_cell); }
        Some(TrayAct::ClearAll) => run_action(core_cell, Action::ClearAllHistory),
        Some(TrayAct::Startup) => if !managed_by_hub { mut_core(core_cell, |c| { let v = !c.config.is_launch_at_login(); c.config.set_launch_at_login(v); }); },
        Some(TrayAct::ToggleBool(f)) => {
            let need_refresh_floats = matches!(f, BoolFlag::Glass | BoolFlag::ExcludeCapture);
            mut_core(core_cell, |c| {
                match f {
                    BoolFlag::Inbox => { c.config.data.inbox_mode = !c.config.data.inbox_mode; c.inbox_mode_flag.store(c.config.data.inbox_mode, Ordering::Relaxed); }
                    BoolFlag::WatchClip => c.config.data.watch_clipboard = !c.config.data.watch_clipboard,
                    BoolFlag::WatchPics => { c.config.data.watch_pictures = !c.config.data.watch_pictures; c.watch_pictures_flag.store(c.config.data.watch_pictures, Ordering::Relaxed); }
                    BoolFlag::WatchDesk => { c.config.data.watch_desktop = !c.config.data.watch_desktop; c.watch_desktop_flag.store(c.config.data.watch_desktop, Ordering::Relaxed); }
                    BoolFlag::Sound => c.config.data.sound_on = !c.config.data.sound_on,
                    BoolFlag::Glass => { c.config.data.glass = !c.config.data.glass; toast::sync_toast_backer(c); }
                    BoolFlag::ExcludeCapture => {
                        c.config.data.exclude_capture = !c.config.data.exclude_capture;
                        let ex = c.config.data.exclude_capture;
                        set_capture_excluded(c.panel.hwnd, ex);
                        set_capture_excluded(c.toast.hwnd, ex);
                        toast::sync_toast_backer(c);
                    }
                }
                c.config.save();
            });
            if need_refresh_floats { float_win::refresh_all_themes(core_cell); }
        }
        Some(TrayAct::ClearHours(h)) => mut_core(core_cell, |c| c.set_auto_clear_hours(h)),
        Some(TrayAct::CustomClear) => if let Some(h) = prompt_custom_auto_clear_hours(clear_h, is_zh) { mut_core(core_cell, |c| c.set_auto_clear_hours(h)); },
        Some(TrayAct::Theme(m)) => { mut_core(core_cell, |c| { c.config.data.theme = m; c.config.save(); if c.panel.is_revealed { render_and_present(c); } }); float_win::refresh_all_themes(core_cell); }
        Some(TrayAct::Lang(l)) => mut_core(core_cell, |c| { c.config.data.language = l.to_string(); c.config.save(); if c.panel.is_revealed { render_and_present(c); } }),
        Some(TrayAct::OpenInbox) => open_file(&get_inbox_dir()),
        Some(TrayAct::CopyContact) => {
            mut_core(core_cell, |c| c.copy_text_feedback("xscanzm"));
            if no_tray {
                mut_core(core_cell, |c| {
                    c.toast.place_on_cursor_monitor();
                    toast::show_toast(c, ToastKind::Info {
                        title: t(is_zh, "已复制作者联系方式", "Contact Copied").into(),
                        detail: t(is_zh, "已将微信号/小红书号 [xscanzm] 复制到剪贴板！", "Copied WeChat/RED ID [xscanzm] to clipboard!").into(),
                        is_error: false,
                    }, 2400);
                });
            } else {
                let mut nid = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: msg_hwnd, uID: TRAY_UID, uFlags: NIF_INFO, dwInfoFlags: NIIF_INFO, ..Default::default() };
                fill_wide_buf(&mut nid.szInfoTitle, t(is_zh, "已复制作者联系方式", "Contact Copied"));
                fill_wide_buf(&mut nid.szInfo, t(is_zh, "已将微信号/小红书号 [xscanzm] 复制到剪贴板！", "Copied WeChat/RED ID [xscanzm] to clipboard!"));
                unsafe { let _ = Shell_NotifyIconW(NIM_MODIFY, &nid); }
            }
        }
        Some(TrayAct::About) => unsafe {
            msg_box(None, t(is_zh, "关于 ClipLine", "About ClipLine"), t(is_zh,
                "ClipLine for Windows (桌贴) v3.0 Native\n\n开发者 / 作者：周一（微信 & 小红书：xscanzm）\n\n• 原生 Rust + Win32 + Direct2D，单文件免安装。\n• 手写便签（待办打勾、贴桌面、折叠与透明度调节），Ctrl+Alt+N。\n• 截图支持贴桌面、QuickLook 快速预览、离线 OCR 识字、纵/横拼长图。\n• 全局即时搜索 Ctrl+Alt+F · 删除 5 秒撤销 · 密码管理器隐私过滤。",
                "ClipLine for Windows v3.0 Native\n\nDeveloper: 周一 (WeChat & RED: xscanzm)\n\n• Native Rust + Win32 + Direct2D single-file app.\n• Sticky Notes (checklists, pin to desktop, shade, opacity), Ctrl+Alt+N.\n• Screenshots: pin to desktop, Quick Look, offline OCR, vertical/horizontal stitch.\n• Search Ctrl+Alt+F · 5s Undo · Password-manager privacy filter."), MB_OK | MB_ICONINFORMATION);
        },
        Some(TrayAct::Quit) => quit_app(core_cell, true),
        None => {}
    }
}

fn quit_app(core_cell: &RefCell<AppCore>, post_quit: bool) {
    let Ok((msg_hwnd, panel_hwnd, toast_hwnd, floats, watcher, no_tray)) = core_cell.try_borrow_mut().map(|mut c| {
        if c.quitting { return Err(()); }
        c.quitting = true;
        unsafe {
            for id in [HOTKEY_TOGGLE, HOTKEY_COPY_SEL, HOTKEY_ESC_SEL, HOTKEY_NEW_MEMO, HOTKEY_SEARCH, HOTKEY_UNDO_SEL] { let _ = UnregisterHotKey(c.msg_hwnd, id); }
            let _ = RemoveClipboardFormatListener(c.msg_hwnd);
        }
        let flushed = c.state.flush_all_undo();
        c.recycle_paths(flushed);
        c.save_notes(); c.save_state();
        c.renderer.release_surface(); c.toast.backer = None; c.toast.surface = None;
        Ok((c.msg_hwnd, c.panel.hwnd, c.toast.hwnd, c.memo_wins.take_all_hwnds(), c.watcher.take(), c.no_tray))
    }).unwrap_or(Err(())) else { return };
    if !no_tray {
        unsafe { let _ = Shell_NotifyIconW(NIM_DELETE, &NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: msg_hwnd, uID: TRAY_UID, ..Default::default() }); }
    }
    if let Some(mut w) = watcher { w.shutdown(); }
    if post_quit {
        unsafe {
            for h in floats.into_iter().chain([toast_hwnd, panel_hwnd, msg_hwnd]).filter(|h| !h.0.is_null()) { let _ = DestroyWindow(h); }
            PostQuitMessage(0);
        }
    }
}

unsafe fn borrow_or_retry(core_cell: &RefCell<AppCore>, hwnd: HWND, f: fn(&mut AppCore), flag: fn(&AppCore) -> &AtomicBool) {
    match core_cell.try_borrow_mut() {
        Ok(mut c) => f(&mut c),
        Err(_) => { if let Ok(c) = core_cell.try_borrow() { flag(&c).store(true, Ordering::Release); } SetTimer(hwnd, ID_TIMER_RETRY_QUEUE, 15, None); }
    }
}

pub unsafe extern "system" fn msg_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_CREATE { stash_create_userdata(hwnd, lparam); return LRESULT(0); }
    let Some(core_cell) = get_userdata::<RefCell<AppCore>>(hwnd) else { return DefWindowProcW(hwnd, msg, wparam, lparam); };
    let tb = TASKBAR_CREATED_MSG.load(Ordering::Relaxed);
    if tb != 0 && msg == tb {
        if let Ok(c) = core_cell.try_borrow() { if !c.no_tray { add_tray_icon(hwnd, c.tray_icon); } }
        return LRESULT(0);
    }
    match msg {
        WM_APP_ACTIVATE => { mut_core(core_cell, |c| reveal_panel(c, true, 0.0)); LRESULT(0) }
        WM_APP_OPEN_MENU => { show_tray_menu(core_cell, hwnd); LRESULT(0) }
        WM_APP_QUIT | WM_CLOSE => { quit_app(core_cell, true); LRESULT(0) }
        WM_CLIPBOARDUPDATE => { borrow_or_retry(core_cell, hwnd, handle_clipboard_update, |c| &c.pending_clip); LRESULT(0) }
        WM_APP_WORKER_EVENT => { borrow_or_retry(core_cell, hwnd, handle_worker_events, |c| &c.pending_worker); LRESULT(0) }
        WM_APP_DROP_FILES | WM_APP_DROP_TEXT => {
            if let Ok((items, worker)) = core_cell.try_borrow().map(|c| (c.drop_queue.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default(), c.worker.clone())) {
                for it in items {
                    match it {
                        DropPayload::Files(f) => if let Some(w) = &worker { w.load_clipboard_files(f); },
                        DropPayload::Text(t) => mut_core(core_cell, |c| if c.state.hang_text(&t).is_some() { c.save_state(); play_tink(c.config.data.sound_on); reveal_panel(c, false, 3.0); }),
                    }
                }
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            match wparam.0 as i32 {
                HOTKEY_TOGGLE => mut_core(core_cell, toggle_panel),
                HOTKEY_NEW_MEMO => run_action(core_cell, Action::NewMemo { anchor: None }),
                HOTKEY_SEARCH => { mut_core(core_cell, |c| reveal_panel(c, true, 0.0)); float_win::open_search_window(core_cell); }
                HOTKEY_UNDO_SEL => run_action(core_cell, Action::RestoreUndo),
                HOTKEY_ESC_SEL => run_action(core_cell, Action::ClearAllSelections),
                HOTKEY_COPY_SEL => if let Some(act) = core_cell.try_borrow().ok().filter(|c| c.panel.is_revealed).and_then(|c| {
                    [&c.state.clip_1, &c.state.clip_2].into_iter().find(|k| k.as_clip().is_some_and(|d| !d.selected_ids.is_empty())).map(|k| Action::CopySelectedSnippets(k.id.clone()))
                        .or_else(|| (c.state.get_selected_screenshot_count() > 0).then_some(Action::CopySelectedShots))
                }) { run_action(core_cell, act); },
                _ => {}
            }
            LRESULT(0)
        }
        WM_TRAY_CALLBACK => {
            match lparam.0 as u32 { WM_LBUTTONUP | WM_LBUTTONDBLCLK => mut_core(core_cell, toggle_panel), WM_RBUTTONUP | WM_CONTEXTMENU => show_tray_menu(core_cell, hwnd), _ => {} }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            mut_core(core_cell, |c| { let mut pt = POINT::default(); let _ = GetCursorPos(&mut pt); c.panel.place_on_monitor(pt); c.refresh_panel(true); });
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            let dark = system_uses_dark_theme();
            if core_cell.try_borrow_mut().is_ok_and(|mut c| { if c.system_dark != dark { c.system_dark = dark; if c.panel.is_revealed { render_and_present(&mut c); } true } else { false } }) {
                float_win::refresh_all_themes(core_cell);
            }
            LRESULT(0)
        }
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => { if wparam.0 != 0 { quit_app(core_cell, false); } LRESULT(0) }
        WM_TIMER => {
            if wparam.0 == ID_TIMER_AUTO_CLEAR {
                if let Ok(mut c) = core_cell.try_borrow_mut() { if c.purge_expired_history() { c.refresh_panel(true); } }
            } else if wparam.0 == ID_TIMER_RETRY_QUEUE {
                let _ = KillTimer(hwnd, ID_TIMER_RETRY_QUEUE);
                if let Ok(mut c) = core_cell.try_borrow_mut() {
                    if c.pending_clip.swap(false, Ordering::AcqRel) { handle_clipboard_update(&mut c); }
                    if c.pending_worker.swap(false, Ordering::AcqRel) { handle_worker_events(&mut c); }
                }
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel::{panel_wnd_proc, ID_TIMER_ANIM, ID_TIMER_GUST, ID_TIMER_HOVER, ID_TIMER_LONG_PRESS};
    use crate::toast::{ID_TOAST_ANIM, ID_TOAST_EXPAND, ID_TOAST_HOLD};
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, ShowWindow, HTTRANSPARENT, SW_HIDE, SW_SHOWNOACTIVATE, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST, WM_NULL, WM_SETCURSOR};

    #[test]
    fn wnd_procs_survive_reentrant_messages_while_core_mutably_borrowed() {
        let temp_dir = std::env::temp_dir().join(format!("clipline_reentrancy3_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).unwrap();
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let core_ptr = Box::into_raw(Box::new(RefCell::new(AppCore {
                inbox_mode_flag: Arc::new(AtomicBool::new(true)), watch_pictures_flag: Arc::new(AtomicBool::new(true)), watch_desktop_flag: Arc::new(AtomicBool::new(false)),
                config: Config::load_from_file(temp_dir.clone(), temp_dir.join("settings.json")),
                state: LineState::default(), renderer: Renderer::new().unwrap(), panel: PanelState::new(), toast: ToastState::new(),
                msg_hwnd: HWND::default(), tray_icon: HICON::default(), last_self_seq: 0, worker: None, watcher: None,
                drop_queue: Arc::new(Mutex::new(Vec::new())), memo_wins: FloatWinManager::default(),
                pending_clip: AtomicBool::new(false), pending_worker: AtomicBool::new(false), quitting: false, system_dark: false,
                no_tray: true, managed_by_hub: false,
            })));
            let msg_class = w!("ClipLineTestMsgClass3");
            let hinst = register_class(msg_class, Some(msg_wnd_proc), IDC_ARROW, Default::default(), false).unwrap();
            let msg_hwnd = CreateWindowExW(Default::default(), msg_class, w!("M"), Default::default(), 0, 0, 0, 0, None, None, hinst, Some(core_ptr as *const _)).unwrap();
            let panel_hwnd = register_and_create_panel(core_ptr).unwrap();
            let toast_hwnd = toast::register_and_create_toast(core_ptr).unwrap();

            let guard = (&*core_ptr).try_borrow_mut().unwrap();
            assert_eq!(SendMessageW(panel_hwnd, WM_NCHITTEST, WPARAM(0), LPARAM(0)), LRESULT(HTTRANSPARENT as isize));
            let _ = panel_wnd_proc(panel_hwnd, WM_NULL, WPARAM(0), LPARAM(0));
            for m in [WM_SETCURSOR, WM_MOUSEMOVE, 0x02A3, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_LBUTTONDBLCLK, WM_RBUTTONUP, WM_MOUSEWHEEL] { let _ = SendMessageW(panel_hwnd, m, WPARAM(120 << 16), LPARAM(0)); }
            for tid in [ID_TIMER_ANIM, ID_TIMER_HOVER, ID_TIMER_GUST, ID_TIMER_LONG_PRESS, ID_TIMER_STARTUP_PEEK] { let _ = SendMessageW(panel_hwnd, WM_TIMER, WPARAM(tid), LPARAM(0)); }
            let _ = ShowWindow(panel_hwnd, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(panel_hwnd, SW_HIDE);
            for m in [WM_CLIPBOARDUPDATE, WM_APP_WORKER_EVENT, WM_APP_ACTIVATE, WM_NULL] { let _ = SendMessageW(msg_hwnd, m, WPARAM(0), LPARAM(0)); }
            for m in [WM_SETCURSOR, WM_MOUSEMOVE, 0x02A3, WM_LBUTTONDOWN] { let _ = SendMessageW(toast_hwnd, m, WPARAM(0), LPARAM(0)); }
            for tid in [ID_TOAST_ANIM, ID_TOAST_HOLD, ID_TOAST_EXPAND] { let _ = SendMessageW(toast_hwnd, WM_TIMER, WPARAM(tid), LPARAM(0)); }
            for h in [toast_hwnd, panel_hwnd, msg_hwnd] { let _ = DestroyWindow(h); }
            drop(guard);
            drop(Box::from_raw(core_ptr));
            CoUninitialize();
        }
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn static_safety_guards_across_all_ui_and_core_modules() {
        for (name, src) in [("src/app.rs", include_str!("app.rs")), ("src/panel.rs", include_str!("panel.rs")), ("src/toast.rs", include_str!("toast.rs")), ("src/float_win.rs", include_str!("float_win.rs")), ("src/win.rs", include_str!("win.rs"))] {
            let prod = src.split("#[cfg(test)]").next().unwrap_or(src);
            for (idx, line) in prod.lines().enumerate() {
                let code = line.split("//").next().unwrap_or("");
                assert!(!code.contains(".borrow(") && !code.contains(".borrow_mut("), "{name}:{} uses panicking RefCell::borrow/borrow_mut", idx + 1);
                assert!(!code.contains("send_to_recycle_bin("), "{name}:{} calls send_to_recycle_bin() on UI thread", idx + 1);
                assert!(!code.contains("GetMessageW(&mut msg, None, 0, 0).into()"), "{name}:{} uses .into() on GetMessageW", idx + 1);
            }
        }
        assert!(!include_str!("sys.rs").split("#[cfg(test)]").next().unwrap_or("").contains(r"C:\Windows"), "src/sys.rs must not hardcode C:\\Windows");
        let app_prod = include_str!("app.rs").split("#[cfg(test)]").next().unwrap_or("");
        assert!(!app_prod.contains("load_clipboard_files(f,") && !app_prod.contains("load_clipboard_files(files,"), "app.rs must not pass move_to_inbox to load_clipboard_files");
        let watcher_prod = include_str!("watcher.rs").split("#[cfg(test)]").next().unwrap_or("");
        assert!(!watcher_prod.contains("fn load_clipboard_files(&self, files: Vec<PathBuf>, move_to_inbox"), "load_clipboard_files must never accept move_to_inbox");
    }
}
