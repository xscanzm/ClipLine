use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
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
    MF_GRAYED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, TPM_LEFTALIGN, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WM_APP, WM_CLIPBOARDUPDATE, WM_CONTEXTMENU, WM_CREATE, WM_HOTKEY,
    WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSEXW,
};

use crate::clipboard::{self, ClipboardSnapshot};
use crate::config::{get_inbox_dir, Config};
use crate::imaging;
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

pub const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
const TRAY_UID: u32 = 1;

pub struct AppCore {
    pub config: Config,
    pub inbox_mode_flag: Arc<AtomicBool>,
    pub state: LineState,
    pub renderer: Renderer,
    pub panel: PanelState,
    pub toast: ToastState,
    pub msg_hwnd: HWND,
    pub tray_icon: HICON,
    pub taskbar_created_msg: u32,
    pub last_self_seq: u32,
    pub worker: Option<WorkerBridge>,
    pub watcher: Option<WatcherHandle>,
    pub quitting: bool,
}

impl AppCore {
    pub fn save_state(&mut self) {
        self.state.save_to_config(&mut self.config);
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
        if let Some(card) = self.state.find_card_mut(card_id) {
            card.copied_row_idx = Some(row_idx);
            card.copied_row_time = now;
            card.nudge(2.5);
        }
    }

    pub fn copy_selected_snippets(&mut self, card_id: &str) -> usize {
        let selected_texts: Vec<String> = match self.state.find_card(card_id) {
            Some(c) if c.is_note() && !c.selected_snippet_ids.is_empty() => c
                .snippets
                .iter()
                .filter(|s| c.selected_snippet_ids.contains(&s.id))
                .map(|s| s.text.clone())
                .collect(),
            _ => return 0,
        };
        if selected_texts.is_empty() {
            return 0;
        }

        let count = selected_texts.len();
        let combined = selected_texts.join("\n");
        if let Some(seq) = clipboard::copy_text(self.msg_hwnd, &combined) {
            self.last_self_seq = seq;
        }
        sound::play_tink(self.config.data.sound_on);
        let now = now_unix_secs();
        if let Some(card) = self.state.find_card_mut(card_id) {
            card.clear_snippet_selection();
            card.copied_row_idx = Some(0);
            card.copied_row_time = now;
            card.nudge(2.5);
        }
        count
    }

    pub fn copy_screenshot(&mut self, card_id: &str) {
        let path = self
            .state
            .find_card(card_id)
            .filter(|c| !c.is_note())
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
        if let Some(card) = self.state.find_card_mut(card_id) {
            card.copied_time = now;
            card.nudge(3.0);
        }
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
        count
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

    pub fn discard_card(&mut self, card_id: &str, quietly: bool) {
        let is_note = self.state.find_card(card_id).map(|c| c.is_note()).unwrap_or(false);
        if is_note {
            self.drop_card_only(card_id, quietly);
            return;
        }
        if self.is_card_in_inbox(card_id) {
            if let Some(p) = self.state.find_card(card_id).and_then(|c| c.path.clone()) {
                if p.exists() {
                    let _ = shell_ops::send_to_recycle_bin(&p);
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

    pub fn markup_card(&mut self, card_id: &str) {
        let Some(card) = self.state.find_card(card_id) else {
            return;
        };
        if card.is_note() {
            if let Some(first) = card.snippets.first() {
                if first.is_url {
                    shell_ops::open_url(&first.text);
                }
            }
            return;
        }
        if let Some(p) = card.path.clone() {
            if p.exists() && shell_ops::open_for_markup(&p) {
                if let Some(w) = &self.worker {
                    w.watch_markup(p);
                }
            }
        }
    }

    pub fn save_card_to_desktop(&mut self, card_id: &str) {
        let Some(p) = self
            .state
            .find_card(card_id)
            .filter(|c| !c.is_note())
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
        for p in to_recycle {
            let _ = shell_ops::send_to_recycle_bin(&p);
        }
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
    let has_initial_items = state.live_count() > 0;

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
        taskbar_created_msg: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
        last_self_seq: clipboard::current_sequence_number(),
        worker: None,
        watcher: None,
        quitting: false,
    };

    let core_ptr = Box::into_raw(Box::new(RefCell::new(core)));

    unsafe {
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
            let mut core_ref = (&*core_ptr).borrow_mut();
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

            add_tray_icon(&core_ref);
            let _ = RegisterHotKey(msg_hwnd, HOTKEY_TOGGLE, MOD_CONTROL | MOD_ALT, 0x54);
            let _ = AddClipboardFormatListener(msg_hwnd);
            set_hover_timer_interval(&mut core_ref.panel, 250);

            if has_initial_items {
                SetTimer(panel_hwnd, ID_TIMER_STARTUP_PEEK, 600, None);
            }
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let boxed = Box::from_raw(core_ptr);
        let mut final_core = boxed.borrow_mut();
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

unsafe fn add_tray_icon(core: &AppCore) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: core.msg_hwnd,
        uID: TRAY_UID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY_CALLBACK,
        hIcon: core.tray_icon,
        ..Default::default()
    };
    fill_wide_buf(&mut nid.szTip, "ClipLine · 桌贴");
    let _ = Shell_NotifyIconW(NIM_ADD, &nid);
}

unsafe fn remove_tray_icon(core: &AppCore) {
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: core.msg_hwnd,
        uID: TRAY_UID,
        ..Default::default()
    };
    let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
}

unsafe fn show_tray_balloon(core: &AppCore, title: &str, body: &str) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: core.msg_hwnd,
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
                    for ep in evicted {
                        if shell_ops::is_in_inbox(&ep, &inbox) && ep.exists() {
                            let _ = shell_ops::send_to_recycle_bin(&ep);
                        }
                    }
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
    let (is_zh, is_revealed, has_items, startup, inbox_mode, watch_clip, sound_on) = {
        let core = core_cell.borrow();
        (
            core.config.is_zh(),
            core.panel.is_revealed,
            core.state.live_count() > 0,
            core.config.is_launch_at_login(),
            core.config.data.inbox_mode,
            core.config.data.watch_clipboard,
            core.config.data.sound_on,
        )
    };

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

        let clear_flags = MF_STRING | if has_items { Default::default() } else { MF_DISABLED | MF_GRAYED };
        add(clear_flags, CMD_CLEAR, if is_zh { "取下所有卡片" } else { "Take everything down" });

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
        CMD_TOGGLE => {
            let mut core = core_cell.borrow_mut();
            toggle_panel(&mut core);
        }
        CMD_CLEAR => {
            let mut core = core_cell.borrow_mut();
            core.clear_all_cards();
            if core.panel.is_revealed {
                render_and_present(&mut core);
                ensure_anim_running(&mut core.panel);
            }
        }
        CMD_STARTUP => {
            let mut core = core_cell.borrow_mut();
            let curr = core.config.is_launch_at_login();
            core.config.set_launch_at_login(!curr);
        }
        CMD_INBOX => {
            let mut core = core_cell.borrow_mut();
            let next = !core.config.data.inbox_mode;
            core.config.data.inbox_mode = next;
            core.inbox_mode_flag.store(next, Ordering::Relaxed);
            core.config.save();
        }
        CMD_CLIP => {
            let mut core = core_cell.borrow_mut();
            core.config.data.watch_clipboard = !core.config.data.watch_clipboard;
            core.config.save();
        }
        CMD_SOUND => {
            let mut core = core_cell.borrow_mut();
            core.config.data.sound_on = !core.config.data.sound_on;
            core.config.save();
        }
        CMD_OPEN_DIR => {
            shell_ops::open_file(&get_inbox_dir());
        }
        CMD_CONTACT => {
            let mut core = core_cell.borrow_mut();
            if let Some(seq) = clipboard::copy_text(core.msg_hwnd, "xscanzm") {
                core.last_self_seq = seq;
            }
            unsafe {
                show_tray_balloon(
                    &core,
                    "已复制作者联系方式",
                    "已将微信号/小红书号 [xscanzm] 复制到剪贴板！",
                );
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
                 • 便签卡片：收纳最近 20 条文本，单点即复制，支持多选合并。\n\
                 • 截图相框：支持多选批量复制与纵向拼长图。\n\
                 • 全局快捷键：Ctrl+Alt+T"
            } else {
                "ClipLine for Windows v2.0.0 Native\n\n\
                 Developer: 周一\n\
                 WeChat & RED: xscanzm\n\
                 Original project: alejandrobujan/tendedero\n\n\
                 • Native Rust + Win32 + Direct2D edition.\n\
                 • Rest pointer at top edge to reveal; move away to hide.\n\
                 • Shortcut: Ctrl+Alt+T"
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
            let mut core = core_cell.borrow_mut();
            quit_app(&mut core);
        }
        _ => {}
    }
}

fn quit_app(core: &mut AppCore) {
    if core.quitting {
        return;
    }
    core.quitting = true;
    unsafe {
        let _ = UnregisterHotKey(core.msg_hwnd, HOTKEY_TOGGLE);
        let _ = UnregisterHotKey(core.msg_hwnd, HOTKEY_COPY_SEL);
        let _ = UnregisterHotKey(core.msg_hwnd, HOTKEY_ESC_SEL);
        let _ = RemoveClipboardFormatListener(core.msg_hwnd);
        remove_tray_icon(core);
    }
    if let Some(mut w) = core.watcher.take() {
        w.shutdown();
    }
    core.renderer.release_surface();
    core.toast.release_surface();
    unsafe {
        if !core.toast.hwnd.0.is_null() {
            let _ = DestroyWindow(core.toast.hwnd);
        }
        if !core.panel.hwnd.0.is_null() {
            let _ = DestroyWindow(core.panel.hwnd);
        }
        if !core.msg_hwnd.0.is_null() {
            let _ = DestroyWindow(core.msg_hwnd);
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

    let taskbar_msg = core_cell.borrow().taskbar_created_msg;
    if taskbar_msg != 0 && msg == taskbar_msg {
        let core = core_cell.borrow();
        add_tray_icon(&core);
        return LRESULT(0);
    }

    match msg {
        WM_CLIPBOARDUPDATE => {
            let mut core = core_cell.borrow_mut();
            handle_clipboard_update(&mut core);
            LRESULT(0)
        }

        WM_APP_WORKER_EVENT => {
            let mut core = core_cell.borrow_mut();
            handle_worker_events(&mut core);
            LRESULT(0)
        }

        WM_HOTKEY => {
            let mut core = core_cell.borrow_mut();
            match wparam.0 as i32 {
                HOTKEY_TOGGLE => toggle_panel(&mut core),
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
            LRESULT(0)
        }

        WM_TRAY_CALLBACK => {
            let ev = lparam.0 as u32;
            match ev {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    let mut core = core_cell.borrow_mut();
                    toggle_panel(&mut core);
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    show_tray_menu(core_cell, hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }

        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
