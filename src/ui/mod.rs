pub mod charts;
pub mod dashboard;
pub mod flyout;
pub mod theme;
pub mod time_bar;
pub mod views;

use crate::ipc::{PipeClient, ServerMsg};
use crate::win32::dwm::{apply_win11_window_style, enumerate_monitors};
use std::time::{Duration, Instant};

pub fn run_flyout_ui(smoke_secs: Option<u64>) {
    let client = match PipeClient::connect("flyout") {
        Ok(c) => c,
        Err(_) => return,
    };

    // Wait briefly for Init message so we know pill position & configured flyout size
    let mut pill_rect = (16, 1392, 332, 1428);
    let mut size = (480.0f32, 620.0f32);
    let mut monitors = enumerate_monitors();
    let deadline = Instant::now() + Duration::from_millis(800);
    let mut buffered_init: Option<ServerMsg> = None;

    while Instant::now() < deadline {
        if let Some(msg) = client.try_recv() {
            if let ServerMsg::Init {
                config,
                pill_rect: pr,
                monitors: mons,
                ..
            } = &msg
            {
                pill_rect = *pr;
                size = config.flyout.size.dimensions();
                monitors = mons.clone();
                buffered_init = Some(msg);
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    // Position cleanly above the pill (converted to logical points via monitor DPI!)
    let mon = monitors
        .iter()
        .find(|m| {
            pill_rect.0 >= m.x
                && pill_rect.0 < m.x + m.width
                && pill_rect.1 >= m.y
                && pill_rect.1 < m.y + m.height
        })
        .or_else(|| monitors.first());
    let scale = mon.map(|m| m.dpi as f32 / 96.0).unwrap_or(1.0);
    let work_x = mon.map(|m| m.work_x as f32 / scale).unwrap_or(0.0);
    let work_y = mon.map(|m| m.work_y as f32 / scale).unwrap_or(0.0);
    let work_w = mon.map(|m| m.work_w as f32 / scale).unwrap_or(1920.0);
    let work_h = mon.map(|m| m.work_h as f32 / scale).unwrap_or(1040.0);

    let px = (pill_rect.0 as f32 / scale).clamp(work_x + 8.0, (work_x + work_w - size.0 - 8.0).max(work_x));
    let py = ((pill_rect.1 as f32 / scale) - size.1 - 8.0).clamp(work_y + 8.0, (work_y + work_h - size.1 - 8.0).max(work_y));

    let native_opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("WinPerfWidget Flyout")
            .with_inner_size(size)
            .with_position([px, py])
            .with_decorations(false)
            .with_always_on_top()
            .with_resizable(false)
            .with_taskbar(false)
            .with_transparent(true),
        ..Default::default()
    };

    let _ = eframe::run_native(
        "WinPerfWidget Flyout",
        native_opts,
        Box::new(move |_cc| {
            let app = flyout::FlyoutApp::new(client, smoke_secs);
            if buffered_init.is_some() {
                app.request_snapshot();
            }
            Ok(Box::new(app))
        }),
    );
    let _ = apply_win11_window_style;
}

pub fn run_dashboard_ui(initial_tab: Option<String>, smoke_secs: Option<u64>) {
    let client = match PipeClient::connect("dashboard") {
        Ok(c) => c,
        Err(_) => return,
    };

    let icon = egui::IconData {
        rgba: include_bytes!("../../icons/icon_32x32.rgba").to_vec(),
        width: 32,
        height: 32,
    };
    let native_opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("WinPerfWidget — Performance & History Studio")
            .with_inner_size([1320.0, 860.0])
            .with_min_inner_size([960.0, 620.0])
            .with_icon(std::sync::Arc::new(icon))
            .with_decorations(true),
        ..Default::default()
    };

    let _ = eframe::run_native(
        "WinPerfWidget Studio",
        native_opts,
        Box::new(move |_cc| {
            Ok(Box::new(dashboard::DashboardApp::new(
                client,
                initial_tab,
                smoke_secs,
            )))
        }),
    );
}
