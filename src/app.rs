use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, RemoveClipboardFormatListener,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, GetWindowLongPtrW, LoadIconW,
    MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, TrackPopupMenuEx, TranslateMessage,
    GWLP_USERDATA, HICON, IDI_APPLICATION, MB_ICONINFORMATION, MB_OK, MF_CHECKED, MF_DISABLED,
    MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, TPM_LEFTALIGN,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CLIPBOARDUPDATE, WM_CONTEXTMENU, WM_CREATE,
    WM_HOTKEY, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW,
};

use crate::clipboard::{self, ClipboardSnapshot};
use crate::config::{format_auto_clear_label, get_inbox_dir, Config, MAX_AUTO_CLEAR_HOURS};
use crate::dialog;
use crate::imaging;
use crate::memo::NotesStore;
use crate::memo_win::{self, MemoWinManager};
use crate::model::now_unix_secs;
use crate::panel::{
    clamp_panel_scroll, ensure_anim_running, register_and_create_panel, render_and_present,
    reveal_panel, set_hover_timer_interval, sync_selection_hotkeys, toggle_panel, PanelState,
    ID_TIMER_STARTUP_PEEK,
};
use crate::renderer::Renderer;
use crate::shell_ops;
use crate::sound;
use crate::state::{normalize_path_key, LineState};
use crate::toast::{self, ToastState};
use crate::watcher::{WatcherHandle, WorkerBridge, WorkerEvent, WM_APP_WORKER_EVENT};

pub const HOTKEY_TOGGLE: i32 = 1001;
pub const HOTKEY_COPY_SEL: i32 = 1002;
pub const HOTKEY_ESC_SEL: i32 = 1003;
pub const HOTKEY_NEW_MEMO: i32 = 1004;

pub const ID_TIMER_AUTO_CLEAR: usize = 2001;
const AUTO_CLEAR_INTERVAL_MS: u32 = 5 * 60 * 1000;

pub const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
const TRAY_UID: u32 = 1;

static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);

pub enum MarkupAction {
    OpenUrl(String),
    EditImage {
        path: PathBuf,
        worker: Option<WorkerBridge>,
    },
}

pub struct AppCore {
    pub config: Config,
    pub inbox_mode_flag: Arc<AtomicBool>,
    pub state: LineState,
    pub renderer: Renderer,
    pub panel: PanelState,
    pub toast: ToastState,
    pub msg_hwnd: HWND,
    pub tray_icon: HICON,
    pub last_self_seq: u32,
    pub worker: Option<WorkerBridge>,
    pub watcher: Option<WatcherHandle>,
    pub memo_wins: MemoWinManager,
    pub quitting: bool,
}

impl AppCore {
    pub fn save_state(&mut self) {
        self.state.save_to_config(&mut self.config);
    }

    pub fn save_notes(&self) {
        self.state
            .to_notes_store()
            .save_to_file(&self.config.notes_file());
    }

    pub fn copy_memo(&mut self, memo_id: &str) {
        let content = self
            .state
            .memos
            .iter()
            .find(|m| m.id == memo_id && !m.falling)
            .map(|m| m.memo_content.clone())
            .unwrap_or_default();
        if content.trim().is_empty() {
            return;
        }
        if let Some(seq) = clipboard::copy_text(self.msg_hwnd, &content) {
            self.last_self_seq = seq;
        }
        sound::play_tink(self.config.data.sound_on);
        let now = now_unix_secs();
        if let Some(m) = self.state.memos.iter_mut().find(|m| m.id == memo_id && !m.falling) {
            m.copied_time = now;
            m.nudge(2.5);
        }
    }

    pub fn is_card_in_inbox(&self, card_id: &str) -> bool {
        let inbox = get_inbox_dir();
        self.state
            .find_card(card_id)
            .and_then(|c| c.path.as_ref())
            .map(|p| shell_ops::is_in_inbox(p, &inbox))
            .unwrap_or(false)
    }

    pub fn copy_snippet(&mut self, snippet_id: &str, card_id: &str, row_idx: usize) {
        let text = self
            .state
            .text_snippets
            .iter()
            .find(|s| s.id == snippet_id)
            .map(|s| s.text.clone());
        let Some(txt) = text else {
            return;
        };

        if let Some(seq) = clipboard::copy_text(self.msg_hwnd, &txt) {
            self.last_self_seq = seq;
        }
        sound::play_tink(self.config.data.sound_on);
        let now = now_unix_secs();
        self.state.touch_snippet(snippet_id, now);
        if let Some(card) = self.state.find_card_mut(card_id) {
            card.copied_row_idx = Some(row_idx);
            card.copied_row_time = now;
            card.nudge(2.5);
        }
        self.save_state();
    }

    pub fn copy_selected_snippets(&mut self, card_id: &str) -> usize {
        let selected: Vec<(String, String)> = match self.state.find_card(card_id) {
            Some(c) if c.is_note() && !c.selected_snippet_ids.is_empty() => c
                .snippets
                .iter()
                .filter(|s| c.selected_snippet_ids.contains(&s.id))
                .map(|s| (s.id.clone(), s.text.clone()))
                .collect(),
            _ => return 0,
        };
        if selected.is_empty() {
            return 0;
        }

        let count = selected.len();
        let selected_ids: Vec<String> = selected.iter().map(|(id, _)| id.clone()).collect();
        let selected_texts: Vec<&str> = selected.iter().map(|(_, t)| t.as_str()).collect();
        let combined = selected_texts.join("\n");
        if let Some(seq) = clipboard::copy_text(self.msg_hwnd, &combined) {
            self.last_self_seq = seq;
        }
        sound::play_tink(self.config.data.sound_on);
        let now = now_unix_secs();
        self.state.touch_snippets(&selected_ids, now);
        if let Some(card) = self.state.find_card_mut(card_id) {
            card.clear_snippet_selection();
            card.copied_row_idx = Some(0);
            card.copied_row_time = now;
            card.nudge(2.5);
        }
        self.save_state();
        count
    }

    pub fn copy_screenshot(&mut self, card_id: &str) {
        let path = self
            .state
            .find_card(card_id)
            .filter(|c| c.is_screenshot())
            .and_then(|c| c.path.clone());
        let Some(p) = path else {
            return;
        };
        if !p.exists() {
            return;
        }
        let dib = imaging::image_file_to_dib_bytes(&p);
        if let Some(seq) = clipboard::copy_single_screenshot(self.msg_hwnd, &p, dib.as_deref()) {
            self.last_self_seq = seq;
        }
        sound::play_tink(self.config.data.sound_on);
        let now = now_unix_secs();
        self.state.touch_screenshot(card_id, now);
        if let Some(card) = self.state.find_card_mut(card_id) {
            card.copied_time = now;
            card.nudge(3.0);
        }
        self.save_state();
    }

    pub fn copy_selected_screenshots(&mut self) -> usize {
        let paths = self.state.get_selected_screenshot_paths();
        if paths.is_empty() {
            return 0;
        }
        let count = paths.len();
        let single_dib = if count == 1 {
            imaging::image_file_to_dib_bytes(&paths[0])
        } else {
            None
        };
        if let Some(seq) = clipboard::copy_multi_screenshots(self.msg_hwnd, &paths, single_dib.as_deref()) {
            self.last_self_seq = seq;
        }
        sound::play_tink(self.config.data.sound_on);
        self.state.clear_selected_screenshots(now_unix_secs());
        self.save_state();
        count
    }

    pub fn purge_expired_history(&mut self) -> bool {
        let res = self
            .state
            .purge_expired(now_unix_secs(), self.config.data.auto_clear_hours);
        if res.is_empty() {
            return false;
        }
        if !res.removed_screenshots.is_empty() {
            let inbox = get_inbox_dir();
            let to_recycle: Vec<PathBuf> = res
                .removed_screenshots
                .into_iter()
                .filter(|p| shell_ops::is_in_inbox(p, &inbox) && p.exists())
                .collect();
            self.recycle_paths(to_recycle);
        }
        self.save_state();
        sync_selection_hotkeys(self);
        true
    }

    pub fn set_auto_clear_hours(&mut self, hours: u32) {
        self.config.data.auto_clear_hours = hours.min(MAX_AUTO_CLEAR_HOURS);
        self.config.save();
        self.purge_expired_history();
        if self.panel.is_revealed {
            clamp_panel_scroll(self);
            render_and_present(self);
            ensure_anim_running(&mut self.panel);
        }
    }

    pub fn request_stitch_selected(&mut self) {
        let paths = self.state.get_selected_screenshot_paths();
        if paths.is_empty() {
            return;
        }
        if let Some(w) = &self.worker {
            w.request_stitch(paths);
        }
    }

    pub fn remove_snippet(&mut self, snippet_id: &str) {
        if self.state.remove_snippet(snippet_id) {
            self.save_state();
        }
    }

    pub fn drop_card_only(&mut self, card_id: &str, quietly: bool) {
        if self.state.drop_card(card_id) {
            if !quietly {
                sound::play_pop(self.config.data.sound_on);
            }
            self.save_state();
        }
    }

    pub fn recycle_paths(&self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        if let Some(w) = &self.worker {
            w.recycle_files(paths);
        } else {
            shell_ops::recycle_files_async(paths);
        }
    }

    pub fn discard_card(&mut self, card_id: &str, quietly: bool) {
        let card_info = self
            .state
            .find_card(card_id)
            .map(|c| (c.is_memo(), c.is_note()));
        match card_info {
            Some((true, _)) => {
                if self.state.drop_memo(card_id) {
                    if !quietly {
                        sound::play_pop(self.config.data.sound_on);
                    }
                    self.save_notes();
                }
            }
            Some((_, true)) => {
                self.drop_card_only(card_id, quietly);
            }
            Some((false, false)) => {
                if self.is_card_in_inbox(card_id) {
                    if let Some(p) = self.state.find_card(card_id).and_then(|c| c.path.clone()) {
                        if p.exists() {
                            self.recycle_paths(vec![p]);
                        }
                    }
                    if !quietly {
                        sound::play_trash(self.config.data.sound_on);
                    }
                    self.drop_card_only(card_id, true);
                } else {
                    self.drop_card_only(card_id, quietly);
                }
            }
            None => {}
        }
    }

    pub fn prepare_markup_action(&self, card_id: &str) -> Option<MarkupAction> {
        let card = self.state.find_card(card_id)?;
        if card.is_memo() {
            return None;
        }
        if card.is_note() {
            let first = card.snippets.first()?;
            if first.is_url {
                return Some(MarkupAction::OpenUrl(first.text.clone()));
            }
            return None;
        }
        let p = card.path.clone()?;
        if p.exists() {
            Some(MarkupAction::EditImage {
                path: p,
                worker: self.worker.clone(),
            })
        } else {
            None
        }
    }

    pub fn save_card_to_desktop(&mut self, card_id: &str) {
        let Some(p) = self
            .state
            .find_card(card_id)
            .filter(|c| c.is_screenshot())
            .and_then(|c| c.path.clone())
        else {
            return;
        };
        if shell_ops::save_to_desktop(&p).is_some() {
            self.drop_card_only(card_id, true);
        }
    }

    pub fn clear_all_cards(&mut self) {
        let inbox = get_inbox_dir();
        let mut seen = std::collections::HashSet::new();
        let mut to_recycle = Vec::new();

        for p in self
            .state
            .screenshots
            .iter()
            .filter(|s| !s.falling)
            .filter_map(|s| s.path.as_ref())
            .filter(|p| shell_ops::is_in_inbox(p, &inbox))
        {
            if seen.insert(normalize_path_key(p)) && p.exists() {
                to_recycle.push(p.clone());
            }
        }
        if let Ok(rd) = std::fs::read_dir(&inbox) {
            for ent in rd.flatten() {
                let p = ent.path();
                if p.is_file() && clipboard::is_image_path(&p) && seen.insert(normalize_path_key(&p)) {
                    to_recycle.push(p);
                }
            }
        }

        if self.state.live_count() == 0 && to_recycle.is_empty() {
            return;
        }
        self.recycle_paths(to_recycle);
        self.state.clear_all();
        sound::play_pop(self.config.data.sound_on);
        self.save_state();
        sync_selection_hotkeys(self);
    }
}

pub fn run_application() -> windows::core::Result<()> {
    let config = Config::load_default();
    let inbox_mode_flag = Arc::new(AtomicBool::new(config.data.inbox_mode));
    let watch_pictures = config.data.watch_pictures;
    let watch_desktop = config.data.watch_desktop;

    let mut state = LineState::new(config.data.max_screenshots);
    state.restore_from_config(&config, imaging::load_thumbnail_from_file);
    let notes_store = NotesStore::load_from_file(&config.notes_file());
    state.restore_memos_from_store(&notes_store);

    let renderer = Renderer::new()?;
    let panel = PanelState::new();
    let toast = ToastState::new(&renderer.dwrite_factory)?;

    let core = AppCore {
        config,
        inbox_mode_flag: inbox_mode_flag.clone(),
        state,
        renderer,
        panel,
        toast,
        msg_hwnd: HWND::default(),
        tray_icon: HICON::default(),
        last_self_seq: clipboard::current_sequence_number(),
        worker: None,
        watcher: None,
        memo_wins: MemoWinManager::default(),
        quitting: false,
    };

    let core_ptr = Box::into_raw(Box::new(RefCell::new(core)));

    unsafe {
        TASKBAR_CREATED_MSG.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
        let hinst = GetModuleHandleW(None)?;
        let msg_class = w!("ClipLineMsgClass");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(msg_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: msg_class,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let msg_hwnd = CreateWindowExW(
            Default::default(),
            msg_class,
            w!("ClipLineMsg"),
            Default::default(),
            0,
            0,
            0,
            0,
            None,
            None,
            hinst,
            Some(core_ptr as *const std::ffi::c_void),
        )?;

        let panel_hwnd = register_and_create_panel(core_ptr)?;
        let toast_hwnd = toast::register_and_create_toast(core_ptr)?;
        #[allow(clippy::manual_dangling_ptr)]
        const ICON_RES_ID: PCWSTR = PCWSTR(1usize as *const u16);
        let tray_icon = LoadIconW(hinst, ICON_RES_ID)
            .or_else(|_| LoadIconW(None, IDI_APPLICATION))
            .unwrap_or_default();

        {
            let mut core_ref = (&*core_ptr)
                .try_borrow_mut()
                .expect("AppCore unborrowed during startup");
            core_ref.msg_hwnd = msg_hwnd;
            core_ref.panel.hwnd = panel_hwnd;
            core_ref.toast.hwnd = toast_hwnd;
            core_ref.tray_icon = tray_icon;

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            core_ref.panel.place_on_monitor(pt);

            let watcher = WatcherHandle::start(
                msg_hwnd,
                watch_pictures,
                watch_desktop,
                inbox_mode_flag,
            );
            core_ref.worker = Some(watcher.bridge.clone());
            core_ref.watcher = Some(watcher);
            core_ref.purge_expired_history();
            let has_initial_items = core_ref.state.live_count() > 0;

            let _ = RegisterHotKey(msg_hwnd, HOTKEY_TOGGLE, MOD_CONTROL | MOD_ALT, 0x54);
            let _ = RegisterHotKey(msg_hwnd, HOTKEY_NEW_MEMO, MOD_CONTROL | MOD_ALT, 0x4E);
            let _ = AddClipboardFormatListener(msg_hwnd);
            set_hover_timer_interval(&mut core_ref.panel, 250);
            SetTimer(msg_hwnd, ID_TIMER_AUTO_CLEAR, AUTO_CLEAR_INTERVAL_MS, None);

            if has_initial_items {
                SetTimer(panel_hwnd, ID_TIMER_STARTUP_PEEK, 600, None);
            }
        }
        add_tray_icon(msg_hwnd, tray_icon);
        memo_win::restore_pinned_desktop_memos(&*core_ptr);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let mut final_core = Box::from_raw(core_ptr).into_inner();
        if let Some(mut w) = final_core.watcher.take() {
            w.shutdown();
        }
        if !final_core.tray_icon.is_invalid() {
            let _ = DestroyIcon(final_core.tray_icon);
        }
    }

    Ok(())
}

fn fill_wide_buf(dst: &mut [u16], text: &str) {
    dst.fill(0);
    for (i, ch) in text.encode_utf16().take(dst.len().saturating_sub(1)).enumerate() {
        dst[i] = ch;
    }
}

unsafe fn add_tray_icon(msg_hwnd: HWND, tray_icon: HICON) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: msg_hwnd,
        uID: TRAY_UID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY_CALLBACK,
        hIcon: tray_icon,
        ..Default::default()
    };
    fill_wide_buf(&mut nid.szTip, "ClipLine · 桌贴");
    let _ = Shell_NotifyIconW(NIM_ADD, &nid);
}

unsafe fn remove_tray_icon(msg_hwnd: HWND) {
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: msg_hwnd,
        uID: TRAY_UID,
        ..Default::default()
    };
    let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
}

unsafe fn show_tray_balloon(msg_hwnd: HWND, title: &str, body: &str) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: msg_hwnd,
        uID: TRAY_UID,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_INFO,
        ..Default::default()
    };
    fill_wide_buf(&mut nid.szInfoTitle, title);
    fill_wide_buf(&mut nid.szInfo, body);
    let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
}

fn handle_clipboard_update(core: &mut AppCore) {
    if !core.config.data.watch_clipboard {
        return;
    }
    let seq = clipboard::current_sequence_number();
    if seq != 0 && seq == core.last_self_seq {
        return;
    }

    match clipboard::read_clipboard(core.msg_hwnd) {
        ClipboardSnapshot::PngBytes(bytes) => {
            if let Some(w) = &core.worker {
                w.send_clipboard_png(bytes);
            }
        }
        ClipboardSnapshot::DibBytes(bytes) => {
            if let Some(w) = &core.worker {
                w.send_clipboard_dib(bytes);
            }
        }
        ClipboardSnapshot::ImageFiles(files) => {
            if let Some(w) = &core.worker {
                w.load_clipboard_files(files);
            }
        }
        ClipboardSnapshot::Text(text) => {
            let is_dup = core
                .worker
                .as_ref()
                .map(|w| w.check_and_mark_text_hash(&text))
                .unwrap_or(false);
            if !is_dup && core.state.hang_text(&text).is_some() {
                core.save_state();
                sound::play_tink(core.config.data.sound_on);
                if core.panel.is_revealed {
                    clamp_panel_scroll(core);
                    render_and_present(core);
                    ensure_anim_running(&mut core.panel);
                } else {
                    core.toast.place_on_cursor_monitor();
                    if !shell_ops::is_fullscreen_active(core.panel.hwnd, core.toast.monitor_rect) {
                        toast::show_toast(core, &text);
                    }
                }
            }
        }
        ClipboardSnapshot::Empty => {}
    }
}

fn handle_worker_events(core: &mut AppCore) {
    let Some(events) = core.worker.as_ref().map(|w| w.drain_events()) else {
        return;
    };
    for ev in events {
        match ev {
            WorkerEvent::NewScreenshot {
                path,
                thumb,
                photo_w,
                photo_h,
            } => {
                let (hung_id, evicted) = core.state.hang_screenshot(path, thumb, photo_w, photo_h);
                if !evicted.is_empty() {
                    let inbox = get_inbox_dir();
                    let evict_paths: Vec<PathBuf> = evicted
                        .into_iter()
                        .filter(|ep| shell_ops::is_in_inbox(ep, &inbox) && ep.exists())
                        .collect();
                    core.recycle_paths(evict_paths);
                }
                if hung_id.is_some() {
                    core.save_state();
                    sound::play_tink(core.config.data.sound_on);
                    reveal_panel(core, false, 3.5);
                }
            }
            WorkerEvent::ThumbReloaded {
                path,
                thumb,
                photo_w,
                photo_h,
            } => {
                if core.state.update_screenshot_thumb(&path, thumb, photo_w, photo_h)
                    && core.panel.is_revealed
                {
                    render_and_present(core);
                }
            }
            WorkerEvent::StitchFinished {
                temp_png_path,
                dib_bytes,
            } => {
                if let Some(seq) =
                    clipboard::copy_stitched_image(core.msg_hwnd, &temp_png_path, &dib_bytes)
                {
                    core.last_self_seq = seq;
                }
                sound::play_tink(core.config.data.sound_on);
                core.state.clear_selected_screenshots(now_unix_secs());
                core.save_state();
                if core.panel.is_revealed {
                    render_and_present(core);
                    ensure_anim_running(&mut core.panel);
                    sync_selection_hotkeys(core);
                }
            }
        }
    }
}

fn show_tray_menu(core_cell: &RefCell<AppCore>, msg_hwnd: HWND) {
    let (
        is_zh,
        is_revealed,
        has_items,
        startup,
        inbox_mode,
        watch_clip,
        sound_on,
        auto_clear_hours,
    ) = {
        let Ok(core) = core_cell.try_borrow() else {
            return;
        };
        (
            core.config.is_zh(),
            core.panel.is_revealed,
            core.state.live_history_count() > 0,
            core.config.is_launch_at_login(),
            core.config.data.inbox_mode,
            core.config.data.watch_clipboard,
            core.config.data.sound_on,
            core.config.data.auto_clear_hours,
        )
    };

    const CMD_NEW_MEMO: usize = 1000;
    const CMD_TOGGLE: usize = 1001;
    const CMD_CLEAR: usize = 1002;
    const CMD_STARTUP: usize = 1003;
    const CMD_INBOX: usize = 1004;
    const CMD_CLIP: usize = 1005;
    const CMD_SOUND: usize = 1006;
    const CMD_OPEN_DIR: usize = 1007;
    const CMD_CONTACT: usize = 1008;
    const CMD_ABOUT: usize = 1009;
    const CMD_QUIT: usize = 1010;
    const CMD_CLEAR_OFF: usize = 1020;
    const CMD_CLEAR_24H: usize = 1021;
    const CMD_CLEAR_48H: usize = 1022;
    const CMD_CLEAR_7D: usize = 1023;
    const CMD_CLEAR_CUSTOM: usize = 1024;

    let cmd = unsafe {
        let Ok(hmenu) = CreatePopupMenu() else {
            return;
        };
        let add = |flags: windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS, id: usize, text: &str| {
            let w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            let _ = AppendMenuW(hmenu, flags, id, PCWSTR(w.as_ptr()));
        };

        add(MF_STRING | MF_DISABLED | MF_GRAYED, 0, "ClipLine (桌贴)");
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());

        let toggle_lbl = if is_zh {
            if is_revealed { "隐藏桌贴\tCtrl+Alt+T" } else { "显示桌贴\tCtrl+Alt+T" }
        } else if is_revealed {
            "Hide line\tCtrl+Alt+T"
        } else {
            "Show line\tCtrl+Alt+T"
        };
        add(MF_STRING, CMD_TOGGLE, toggle_lbl);
        add(
            MF_STRING,
            CMD_NEW_MEMO,
            if is_zh { "新建便签\tCtrl+Alt+N" } else { "New sticky note\tCtrl+Alt+N" },
        );

        let clear_flags = MF_STRING | if has_items { Default::default() } else { MF_DISABLED | MF_GRAYED };
        add(
            clear_flags,
            CMD_CLEAR,
            if is_zh { "清空截图与剪贴历史" } else { "Clear shots & clipboard history" },
        );

        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());

        let chk = |on: bool| MF_STRING | if on { MF_CHECKED } else { MF_UNCHECKED };
        add(chk(startup), CMD_STARTUP, if is_zh { "开机自动启动" } else { "Open at login" });
        add(
            chk(inbox_mode),
            CMD_INBOX,
            if is_zh { "接管系统截图 (保存并跳过桌面)" } else { "Handle screenshots" },
        );
        add(
            chk(watch_clip),
            CMD_CLIP,
            if is_zh { "自动收录剪贴板 (截图与文本)" } else { "Watch clipboard" },
        );
        add(chk(sound_on), CMD_SOUND, if is_zh { "音效提示" } else { "Sounds" });

        let clear_label = format_auto_clear_label(auto_clear_hours, is_zh);
        if let Ok(hsub) = CreatePopupMenu() {
            let add_sub = |flags: windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS,
                           id: usize,
                           text: &str| {
                let w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
                let _ = AppendMenuW(hsub, flags, id, PCWSTR(w.as_ptr()));
            };
            let is_custom = !matches!(auto_clear_hours, 0 | 24 | 48 | 168);
            add_sub(
                chk(auto_clear_hours == 24),
                CMD_CLEAR_24H,
                if is_zh { "24 小时" } else { "24 hours" },
            );
            add_sub(
                chk(auto_clear_hours == 48),
                CMD_CLEAR_48H,
                if is_zh { "48 小时（默认）" } else { "48 hours (Default)" },
            );
            add_sub(
                chk(auto_clear_hours == 168),
                CMD_CLEAR_7D,
                if is_zh { "7 天" } else { "7 days" },
            );
            let custom_lbl = if is_custom {
                if is_zh {
                    format!("自定义（{clear_label}）...")
                } else {
                    format!("Custom ({clear_label})...")
                }
            } else if is_zh {
                "自定义...".to_string()
            } else {
                "Custom...".to_string()
            };
            add_sub(chk(is_custom), CMD_CLEAR_CUSTOM, &custom_lbl);
            let _ = AppendMenuW(hsub, MF_SEPARATOR, 0, PCWSTR::null());
            add_sub(
                chk(auto_clear_hours == 0),
                CMD_CLEAR_OFF,
                if is_zh { "不自动清除" } else { "Never (Off)" },
            );
            let _ = AppendMenuW(hsub, MF_SEPARATOR, 0, PCWSTR::null());
            add_sub(
                MF_STRING | MF_DISABLED | MF_GRAYED,
                0,
                if is_zh { "截图与文本通用 · 复制使用自动顺延" } else { "Shots & text · Copy resets timer" },
            );

            let parent_lbl = if is_zh {
                format!("自动清除历史（{clear_label}）")
            } else {
                format!("Auto-clear history ({clear_label})")
            };
            let pw: Vec<u16> = parent_lbl.encode_utf16().chain(std::iter::once(0)).collect();
            let _ = AppendMenuW(hmenu, MF_STRING | MF_POPUP, hsub.0 as usize, PCWSTR(pw.as_ptr()));
        }

        add(
            MF_STRING,
            CMD_OPEN_DIR,
            if is_zh { "打开截图收纳箱..." } else { "Open screenshots folder..." },
        );

        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
        add(MF_STRING | MF_DISABLED | MF_GRAYED, 0, if is_zh { "作者：周一" } else { "Author: 周一" });
        add(
            MF_STRING,
            CMD_CONTACT,
            if is_zh {
                "微信 & 小红书：xscanzm（点击复制）"
            } else {
                "WeChat & RED: xscanzm (Click to copy)"
            },
        );
        add(MF_STRING, CMD_ABOUT, if is_zh { "关于 ClipLine..." } else { "About ClipLine..." });
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
        add(MF_STRING, CMD_QUIT, if is_zh { "退出 ClipLine" } else { "Quit ClipLine" });

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(msg_hwnd);
        let chosen = TrackPopupMenuEx(
            hmenu,
            (TPM_LEFTALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD).0,
            pt.x,
            pt.y,
            msg_hwnd,
            None,
        );
        let _ = PostMessageW(msg_hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(hmenu);
        chosen.0 as usize
    };

    match cmd {
        CMD_NEW_MEMO => {
            let new_id = if let Ok(mut core) = core_cell.try_borrow_mut() {
                let id = core.state.add_memo(String::new(), 0);
                core.save_notes();
                if core.panel.is_revealed {
                    clamp_panel_scroll(&mut core);
                    render_and_present(&mut core);
                    ensure_anim_running(&mut core.panel);
                }
                Some(id)
            } else {
                None
            };
            if let Some(id) = new_id {
                memo_win::open_or_focus_memo_window(core_cell, &id, None);
            }
        }
        CMD_TOGGLE => {
            if let Ok(mut core) = core_cell.try_borrow_mut() {
                toggle_panel(&mut core);
            }
        }
        CMD_CLEAR => {
            if let Ok(mut core) = core_cell.try_borrow_mut() {
                core.clear_all_cards();
                if core.panel.is_revealed {
                    render_and_present(&mut core);
                    ensure_anim_running(&mut core.panel);
                }
            }
        }
        CMD_STARTUP => {
            if let Ok(mut core) = core_cell.try_borrow_mut() {
                let curr = core.config.is_launch_at_login();
                core.config.set_launch_at_login(!curr);
            }
        }
        CMD_INBOX => {
            if let Ok(mut core) = core_cell.try_borrow_mut() {
                let next = !core.config.data.inbox_mode;
                core.config.data.inbox_mode = next;
                core.inbox_mode_flag.store(next, Ordering::Relaxed);
                core.config.save();
            }
        }
        CMD_CLIP => {
            if let Ok(mut core) = core_cell.try_borrow_mut() {
                core.config.data.watch_clipboard = !core.config.data.watch_clipboard;
                core.config.save();
            }
        }
        CMD_SOUND => {
            if let Ok(mut core) = core_cell.try_borrow_mut() {
                core.config.data.sound_on = !core.config.data.sound_on;
                core.config.save();
            }
        }
        CMD_CLEAR_OFF => {
            if let Ok(mut core) = core_cell.try_borrow_mut() {
                core.set_auto_clear_hours(0);
            }
        }
        CMD_CLEAR_24H => {
            if let Ok(mut core) = core_cell.try_borrow_mut() {
                core.set_auto_clear_hours(24);
            }
        }
        CMD_CLEAR_48H => {
            if let Ok(mut core) = core_cell.try_borrow_mut() {
                core.set_auto_clear_hours(48);
            }
        }
        CMD_CLEAR_7D => {
            if let Ok(mut core) = core_cell.try_borrow_mut() {
                core.set_auto_clear_hours(168);
            }
        }
        CMD_CLEAR_CUSTOM => {
            if let Some(hours) = dialog::prompt_custom_auto_clear_hours(auto_clear_hours, is_zh) {
                if let Ok(mut core) = core_cell.try_borrow_mut() {
                    core.set_auto_clear_hours(hours);
                }
            }
        }
        CMD_OPEN_DIR => {
            shell_ops::open_file(&get_inbox_dir());
        }
        CMD_CONTACT => {
            let copied = if let Ok(mut core) = core_cell.try_borrow_mut() {
                if let Some(seq) = clipboard::copy_text(core.msg_hwnd, "xscanzm") {
                    core.last_self_seq = seq;
                }
                true
            } else {
                false
            };
            if copied {
                unsafe {
                    show_tray_balloon(
                        msg_hwnd,
                        "已复制作者联系方式",
                        "已将微信号/小红书号 [xscanzm] 复制到剪贴板！",
                    );
                }
            }
        }
        CMD_ABOUT => {
            let title = if is_zh { "关于 ClipLine" } else { "About ClipLine" };
            let body = if is_zh {
                "ClipLine for Windows (桌贴) v2.0.0 Native\n\n\
                 开发者 / 作者：周一\n\
                 微信 & 小红书：xscanzm\n\
                 原项目灵感：alejandrobujan/tendedero\n\n\
                 • Rust + Win32 + Direct2D 原生极速版，单文件免安装。\n\
                 • 鼠标移至屏幕顶部滑下，移开自动收起。\n\
                 • 便签：支持多张彩色便签、待办打勾与一键贴到桌面（永不自动过期），快捷键 Ctrl+Alt+N。\n\
                 • 剪贴文本：收纳最近 20 条复制文本，单点即复制，支持多选合并与固定为便签。\n\
                 • 截图相框：支持多选批量复制与纵向拼长图。\n\
                 • 自动清理：默认 48 小时清除未使用截图与剪贴文本，复制使用自动顺延。\n\
                 • 全局快捷键：Ctrl+Alt+T"
            } else {
                "ClipLine for Windows v2.0.0 Native\n\n\
                 Developer: 周一\n\
                 WeChat & RED: xscanzm\n\
                 Original project: alejandrobujan/tendedero\n\n\
                 • Native Rust + Win32 + Direct2D edition.\n\
                 • Sticky Notes (checklists + pin to desktop, Ctrl+Alt+N).\n\
                 • Clipboard Text & Screenshots (Ctrl+Alt+T).\n\
                 • Auto-clear unused history (48h default, resets when copied)."
            };
            let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
            let body_w: Vec<u16> = body.encode_utf16().chain(std::iter::once(0)).collect();
            unsafe {
                MessageBoxW(
                    None,
                    PCWSTR(body_w.as_ptr()),
                    PCWSTR(title_w.as_ptr()),
                    MB_OK | MB_ICONINFORMATION,
                );
            }
        }
        CMD_QUIT => {
            quit_app(core_cell);
        }
        _ => {}
    }
}

fn quit_app(core_cell: &RefCell<AppCore>) {
    let (msg_hwnd, panel_hwnd, toast_hwnd, memo_hwnds, watcher) = {
        let Ok(mut core) = core_cell.try_borrow_mut() else {
            return;
        };
        if core.quitting {
            return;
        }
        core.quitting = true;
        unsafe {
            let _ = UnregisterHotKey(core.msg_hwnd, HOTKEY_TOGGLE);
            let _ = UnregisterHotKey(core.msg_hwnd, HOTKEY_COPY_SEL);
            let _ = UnregisterHotKey(core.msg_hwnd, HOTKEY_ESC_SEL);
            let _ = UnregisterHotKey(core.msg_hwnd, HOTKEY_NEW_MEMO);
            let _ = RemoveClipboardFormatListener(core.msg_hwnd);
        }
        core.save_notes();
        core.renderer.release_surface();
        core.toast.release_surface();
        let m_hwnds = core.memo_wins.take_all_hwnds();
        (core.msg_hwnd, core.panel.hwnd, core.toast.hwnd, m_hwnds, core.watcher.take())
    };

    unsafe {
        remove_tray_icon(msg_hwnd);
    }
    if let Some(mut w) = watcher {
        w.shutdown();
    }
    unsafe {
        for mh in memo_hwnds {
            if !mh.0.is_null() {
                let _ = DestroyWindow(mh);
            }
        }
        if !toast_hwnd.0.is_null() {
            let _ = DestroyWindow(toast_hwnd);
        }
        if !panel_hwnd.0.is_null() {
            let _ = DestroyWindow(panel_hwnd);
        }
        if !msg_hwnd.0.is_null() {
            let _ = DestroyWindow(msg_hwnd);
        }
        PostQuitMessage(0);
    }
}

pub unsafe extern "system" fn msg_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CREATE {
        let cs = &*(lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        return LRESULT(0);
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<AppCore>;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let core_cell = &*ptr;

    let taskbar_msg = TASKBAR_CREATED_MSG.load(Ordering::Relaxed);
    if taskbar_msg != 0 && msg == taskbar_msg {
        if let Some(tray_icon) = core_cell.try_borrow().ok().map(|c| c.tray_icon) {
            add_tray_icon(hwnd, tray_icon);
        }
        return LRESULT(0);
    }

    match msg {
        WM_CLIPBOARDUPDATE => {
            match core_cell.try_borrow_mut() {
                Ok(mut core) => handle_clipboard_update(&mut core),
                Err(_) => {
                    let _ = PostMessageW(hwnd, WM_CLIPBOARDUPDATE, wparam, lparam);
                }
            }
            LRESULT(0)
        }

        WM_APP_WORKER_EVENT => {
            match core_cell.try_borrow_mut() {
                Ok(mut core) => handle_worker_events(&mut core),
                Err(_) => {
                    let _ = PostMessageW(hwnd, WM_APP_WORKER_EVENT, wparam, lparam);
                }
            }
            LRESULT(0)
        }

        WM_HOTKEY => {
            let mut new_memo_to_open: Option<String> = None;
            if let Ok(mut core) = core_cell.try_borrow_mut() {
                match wparam.0 as i32 {
                    HOTKEY_TOGGLE => toggle_panel(&mut core),
                    HOTKEY_NEW_MEMO => {
                        let id = core.state.add_memo(String::new(), 0);
                        core.save_notes();
                        if core.panel.is_revealed {
                            clamp_panel_scroll(&mut core);
                            render_and_present(&mut core);
                            ensure_anim_running(&mut core.panel);
                        }
                        new_memo_to_open = Some(id);
                    }
                    HOTKEY_COPY_SEL => {
                        if core.panel.is_revealed {
                            let note_id = [core.state.note_card_1.id.clone(), core.state.note_card_2.id.clone()]
                                .into_iter()
                                .find(|id| {
                                    core.state
                                        .find_card(id)
                                        .map(|c| !c.selected_snippet_ids.is_empty())
                                        .unwrap_or(false)
                                });
                            if let Some(nid) = note_id {
                                core.copy_selected_snippets(&nid);
                            } else if core.state.get_selected_screenshot_count() > 0 {
                                core.copy_selected_screenshots();
                            }
                            render_and_present(&mut core);
                            ensure_anim_running(&mut core.panel);
                            sync_selection_hotkeys(&mut core);
                        }
                    }
                    HOTKEY_ESC_SEL if core.panel.is_revealed && core.state.has_any_selection() => {
                        core.state.clear_all_selections();
                        render_and_present(&mut core);
                        sync_selection_hotkeys(&mut core);
                    }
                    _ => {}
                }
            }
            if let Some(mid) = new_memo_to_open {
                memo_win::open_or_focus_memo_window(core_cell, &mid, None);
            }
            LRESULT(0)
        }

        WM_TRAY_CALLBACK => {
            let ev = lparam.0 as u32;
            match ev {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    if let Ok(mut core) = core_cell.try_borrow_mut() {
                        toggle_panel(&mut core);
                    }
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    show_tray_menu(core_cell, hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }

        WM_TIMER => {
            if wparam.0 == ID_TIMER_AUTO_CLEAR {
                if let Ok(mut core) = core_cell.try_borrow_mut() {
                    if core.purge_expired_history() && core.panel.is_revealed {
                        clamp_panel_scroll(&mut core);
                        render_and_present(&mut core);
                        ensure_anim_running(&mut core.panel);
                    }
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
    use crate::panel::{
        ID_TIMER_ANIM, ID_TIMER_GUST, ID_TIMER_HOVER, ID_TIMER_LONG_PRESS, ID_TIMER_STARTUP_PEEK,
    };
    use crate::toast::{ID_TOAST_ANIM, ID_TOAST_EXPAND, ID_TOAST_HOLD};
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, ShowWindow, HTTRANSPARENT, SW_HIDE, SW_SHOWNOACTIVATE, WM_LBUTTONDOWN,
        WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST, WM_SETCURSOR, WM_TIMER,
    };

    #[test]
    fn wnd_procs_survive_reentrant_messages_while_core_mutably_borrowed() {
        let temp_dir = std::env::temp_dir().join(format!(
            "clipline_reentrancy_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).unwrap();
        let cfg_file = temp_dir.join("settings.json");

        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let config = Config::load_from_file(temp_dir.clone(), cfg_file);
            let inbox_mode_flag = Arc::new(AtomicBool::new(config.data.inbox_mode));
            let state = LineState::new(config.data.max_screenshots);
            let renderer = Renderer::new().unwrap();
            let panel = PanelState::new();
            let toast = ToastState::new(&renderer.dwrite_factory).unwrap();

            let core = AppCore {
                config,
                inbox_mode_flag,
                state,
                renderer,
                panel,
                toast,
                msg_hwnd: HWND::default(),
                tray_icon: HICON::default(),
                last_self_seq: 0,
                worker: None,
                watcher: None,
                memo_wins: MemoWinManager::default(),
                quitting: false,
            };

            let core_ptr = Box::into_raw(Box::new(RefCell::new(core)));
            let hinst = GetModuleHandleW(None).unwrap();
            let msg_class = w!("ClipLineTestMsgClass");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(msg_wnd_proc),
                hInstance: hinst.into(),
                lpszClassName: msg_class,
                ..Default::default()
            };
            RegisterClassExW(&wc);

            let taskbar_msg = RegisterWindowMessageW(w!("TaskbarCreated"));
            TASKBAR_CREATED_MSG.store(taskbar_msg, Ordering::Relaxed);

            let msg_hwnd = CreateWindowExW(
                Default::default(),
                msg_class,
                w!("ClipLineTestMsg"),
                Default::default(),
                0,
                0,
                0,
                0,
                None,
                None,
                hinst,
                Some(core_ptr as *const std::ffi::c_void),
            )
            .unwrap();
            let panel_hwnd = register_and_create_panel(core_ptr).unwrap();
            let toast_hwnd = toast::register_and_create_toast(core_ptr).unwrap();

            // Simulate nested Win32/COM message loop re-entering all 3 windows while AppCore is mutably borrowed.
            let guard = (&*core_ptr).try_borrow_mut().unwrap();

            let ht = SendMessageW(panel_hwnd, WM_NCHITTEST, WPARAM(0), LPARAM(0));
            assert_eq!(ht, LRESULT(HTTRANSPARENT as isize));
            let _ = SendMessageW(panel_hwnd, WM_SETCURSOR, WPARAM(0), LPARAM(0));
            let _ = SendMessageW(panel_hwnd, WM_MOUSEMOVE, WPARAM(0), LPARAM(0));
            let _ = SendMessageW(panel_hwnd, 0x02A3, WPARAM(0), LPARAM(0));
            let _ = SendMessageW(panel_hwnd, WM_LBUTTONDOWN, WPARAM(0), LPARAM(0));
            let _ = SendMessageW(panel_hwnd, WM_LBUTTONUP, WPARAM(0), LPARAM(0));
            let _ = SendMessageW(panel_hwnd, WM_LBUTTONDBLCLK, WPARAM(0), LPARAM(0));
            let _ = SendMessageW(panel_hwnd, WM_RBUTTONUP, WPARAM(0), LPARAM(0));
            let _ = SendMessageW(panel_hwnd, WM_MOUSEWHEEL, WPARAM(120 << 16), LPARAM(0));
            for tid in [
                ID_TIMER_ANIM,
                ID_TIMER_HOVER,
                ID_TIMER_GUST,
                ID_TIMER_LONG_PRESS,
                ID_TIMER_STARTUP_PEEK,
            ] {
                let _ = SendMessageW(panel_hwnd, WM_TIMER, WPARAM(tid), LPARAM(0));
            }
            let _ = ShowWindow(panel_hwnd, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(panel_hwnd, SW_HIDE);

            let _ = SendMessageW(msg_hwnd, WM_CLIPBOARDUPDATE, WPARAM(0), LPARAM(0));
            let _ = SendMessageW(msg_hwnd, WM_APP_WORKER_EVENT, WPARAM(0), LPARAM(0));
            let _ = SendMessageW(msg_hwnd, WM_HOTKEY, WPARAM(HOTKEY_TOGGLE as usize), LPARAM(0));
            let _ = SendMessageW(msg_hwnd, WM_TRAY_CALLBACK, WPARAM(0), LPARAM(WM_LBUTTONUP as isize));
            if taskbar_msg != 0 {
                let _ = SendMessageW(msg_hwnd, taskbar_msg, WPARAM(0), LPARAM(0));
            }
            let _ = SendMessageW(msg_hwnd, WM_TIMER, WPARAM(ID_TIMER_AUTO_CLEAR), LPARAM(0));
            let _ = SendMessageW(msg_hwnd, WM_NULL, WPARAM(0), LPARAM(0));

            let _ = SendMessageW(toast_hwnd, WM_SETCURSOR, WPARAM(0), LPARAM(0));
            let _ = SendMessageW(toast_hwnd, WM_MOUSEMOVE, WPARAM(0), LPARAM(0));
            let _ = SendMessageW(toast_hwnd, 0x02A3, WPARAM(0), LPARAM(0));
            let _ = SendMessageW(toast_hwnd, WM_LBUTTONDOWN, WPARAM(0), LPARAM(0));
            for tid in [ID_TOAST_ANIM, ID_TOAST_HOLD, ID_TOAST_EXPAND] {
                let _ = SendMessageW(toast_hwnd, WM_TIMER, WPARAM(tid), LPARAM(0));
            }
            let _ = ShowWindow(toast_hwnd, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(toast_hwnd, SW_HIDE);

            let _ = DestroyWindow(toast_hwnd);
            let _ = DestroyWindow(panel_hwnd);
            let _ = DestroyWindow(msg_hwnd);

            drop(guard);
            drop(Box::from_raw(core_ptr));
            CoUninitialize();
        }

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn ui_modules_forbid_panicking_borrows_and_ui_thread_recycle_bin() {
        let modules = [
            ("src/app.rs", include_str!("app.rs")),
            ("src/panel.rs", include_str!("panel.rs")),
            ("src/toast.rs", include_str!("toast.rs")),
            ("src/dialog.rs", include_str!("dialog.rs")),
            ("src/memo_win.rs", include_str!("memo_win.rs")),
        ];

        for (name, src) in modules {
            let prod = src.split("#[cfg(test)]").next().unwrap_or(src);
            for (idx, line) in prod.lines().enumerate() {
                let code = line.split("//").next().unwrap_or("");
                assert!(
                    !code.contains(".borrow(") && !code.contains(".borrow_mut("),
                    "{name}:{} calls RefCell::borrow()/borrow_mut(). Do not call RefCell::borrow()/borrow_mut() in Win32 UI modules — nested Win32/COM message pumps will panic! Use try_borrow()/try_borrow_mut() instead.",
                    idx + 1
                );
                assert!(
                    !code.contains("send_to_recycle_bin("),
                    "{name}:{} calls send_to_recycle_bin(). Do not call shell_ops::send_to_recycle_bin() on the UI thread — SHFileOperationW pumps a nested Win32 message loop! Queue paths via AppCore::recycle_paths() -> WorkerTask::RecycleFiles instead.",
                    idx + 1
                );
            }
        }
    }
}
