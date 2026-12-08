#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod clipboard;
mod config;
mod dialog;
mod drag_drop;
mod icons;
mod imaging;
mod layout;
mod memo;
mod memo_win;
mod model;
mod panel;
mod renderer;
mod shell_ops;
mod sound;
mod state;
mod toast;
mod watcher;

use std::fs::OpenOptions;
use std::io::Write;
use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwareness, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    PROCESS_PER_MONITOR_DPI_AWARE,
};

fn setup_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let log_path = config::get_app_data_dir().join("app_error.log");
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_path) {
            let _ = writeln!(f, "\n--- ClipLine Panic ---\n{info}");
        }
    }));
}

fn enable_dpi_awareness() {
    unsafe {
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_err() {
            let _ = SetProcessDpiAwareness(PROCESS_PER_MONITOR_DPI_AWARE);
        }
    }
}

fn main() {
    setup_panic_hook();
    enable_dpi_awareness();

    unsafe {
        let Ok(mutex) = CreateMutexW(None, false, w!("ClipLineWindowsAppMutex_Unique")) else {
            return;
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(mutex);
            return;
        }

        let _ = OleInitialize(None);
        if let Err(e) = app::run_application() {
            let log_path = config::get_app_data_dir().join("app_error.log");
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_path) {
                let _ = writeln!(f, "\n--- Application Error ---\n{e:?}");
            }
        }
        OleUninitialize();
        let _ = CloseHandle(mutex);
    }
}
