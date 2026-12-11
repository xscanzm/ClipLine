#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod draw;
mod float_win;
mod i18n;
mod imaging;
mod layout;
mod model;
mod panel;
mod render;
mod state;
mod storage;
mod sys;
mod toast;
mod transfer;
mod watcher;
mod win;

use std::fs::OpenOptions;
use std::io::Write;
use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, LPARAM, WPARAM};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwareness, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    PROCESS_PER_MONITOR_DPI_AWARE,
};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW};

const MAX_LOG_BYTES: u64 = 512 * 1024;

fn append_error_log(kind: &str, msg: &str) {
    let log_path = storage::get_app_data_dir().join("app_error.log");
    if let Ok(meta) = std::fs::metadata(&log_path) {
        if meta.len() > MAX_LOG_BYTES {
            let bak = storage::get_app_data_dir().join("app_error.log.old");
            let _ = std::fs::rename(&log_path, &bak);
        }
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_path) {
        let ts = model::now_unix_secs() as u64;
        let _ = writeln!(f, "\n--- ClipLine v{} {kind} @{ts} ---\n{msg}", env!("CARGO_PKG_VERSION"));
    }
}

fn enable_dpi_awareness() {
    unsafe {
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_err() {
            let _ = SetProcessDpiAwareness(PROCESS_PER_MONITOR_DPI_AWARE);
        }
    }
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        append_error_log("Panic", &info.to_string());
    }));
    enable_dpi_awareness();

    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--quit") {
        unsafe {
            if let Ok(existing) = FindWindowW(w!("ClipLineMsgClass"), None) {
                if !existing.0.is_null() {
                    let _ = PostMessageW(existing, app::WM_APP_QUIT, WPARAM(0), LPARAM(0));
                }
            }
        }
        return;
    }
    let opts = app::LaunchOpts {
        no_tray: args.iter().any(|a| a == "--no-tray"),
        managed_by_hub: args.iter().any(|a| a == "--managed-by-hub"),
    };

    unsafe {
        let Ok(mutex) = CreateMutexW(None, false, w!("ClipLineWindowsAppMutex_Unique")) else {
            return;
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(existing) = FindWindowW(w!("ClipLineMsgClass"), None) {
                if !existing.0.is_null() {
                    let _ = PostMessageW(existing, app::WM_APP_ACTIVATE, WPARAM(0), LPARAM(0));
                }
            }
            let _ = CloseHandle(mutex);
            return;
        }

        let _ = OleInitialize(None);
        if let Err(e) = app::run_application(opts) {
            append_error_log("Error", &format!("{e:?}"));
        }
        OleUninitialize();
        let _ = CloseHandle(mutex);
    }
}
