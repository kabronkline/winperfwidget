#![windows_subsystem = "windows"]

#[allow(dead_code)]
mod config;
#[allow(dead_code)]
mod format;
#[allow(dead_code)]
mod ipc;
#[allow(dead_code)]
mod model;
#[allow(dead_code)]
mod telemetry;
mod ui;
#[allow(dead_code)]
mod win32 {
    #[path = "dwm.rs"]
    pub mod dwm;
}

use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == ui::gpu_extras::LIMITS_ARG) {
        return ui::gpu_extras::print_limits();
    }
    let smoke_secs: Option<u64> = args
        .iter()
        .position(|a| a == "--smoke-secs")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse().ok());
    let mode = args
        .iter()
        .position(|a| a == "--ui")
        .and_then(|i| args.get(i + 1))
        .map(|s| s.as_str())
        .unwrap_or("flyout");
    let tab = args
        .iter()
        .position(|a| a == "--tab")
        .and_then(|i| args.get(i + 1))
        .cloned();

    if mode == "widgets-board" {
        // Windows 10 has no board, and on Windows 11 it can be uninstalled.
        if !telemetry::system_state::open_widgets_board() {
            let _ = ipc::try_send_oneshot(ipc::ClientMsg::ToggleFlyout);
        }
    } else if mode == "dashboard" {
        ui::run_dashboard_ui(tab, smoke_secs);
    } else {
        ui::run_flyout_ui(smoke_secs);
    }
}
