pub mod charts;
pub mod dashboard;
pub mod display_link;
pub mod flyout;
pub mod gpu_extras;
mod nvapi;
mod painter;
pub mod theme;
pub mod time_bar;
pub mod tpm;
pub mod views;
pub mod window;

use crate::ipc::{PipeClient, ServerMsg};
use crate::win32::dwm::{apply_win11_window_style, enumerate_monitors};
use std::sync::mpsc::TryRecvError;
use std::time::{Duration, Instant};

/// Returns the next message from the background process. Closes the window once that process has
/// ended, because it can show nothing new after that.
pub fn next_message(client: &PipeClient, ctx: &egui::Context) -> Option<ServerMsg> {
    let msg = client.try_recv();
    if matches!(msg, Err(TryRecvError::Disconnected)) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
    msg.ok()
}

pub fn run_flyout_ui(smoke_secs: Option<u64>) {
    let client = match PipeClient::connect("flyout", 10) {
        Ok(c) => c,
        Err(_) => return,
    };
    let gpu_extras = gpu_extras::GpuExtras::start();

    // Wait briefly for Init message so we know pill position & configured flyout size
    let mut pill_rect = (16, 1392, 332, 1428);
    let mut size = (480.0f32, 620.0f32);
    let mut monitors = enumerate_monitors();
    let deadline = Instant::now() + Duration::from_millis(800);
    let mut buffered_init: Option<ServerMsg> = None;

    while Instant::now() < deadline {
        let received = client.try_recv();
        if matches!(received, Err(TryRecvError::Disconnected)) {
            return;
        }
        if let Ok(msg) = received {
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

    let viewport = egui::ViewportBuilder::default()
        .with_title("Performance")
        .with_inner_size(size)
        .with_position([px, py])
        .with_decorations(false)
        .with_always_on_top()
        .with_resizable(false)
        .with_taskbar(false)
        .with_transparent(true);

    window::run(viewport, move |ctx| {
        let waker = ctx.clone();
        client.set_waker(move || waker.request_repaint());
        let app = flyout::FlyoutApp::new(client, gpu_extras, smoke_secs);
        if buffered_init.is_some() {
            app.request_snapshot();
        }
        Box::new(app)
    });
    let _ = apply_win11_window_style;
}

/// Something that takes a moment to read, so it is read in the background.
pub struct Loaded<T> {
    value: Option<T>,
    pending: Option<std::sync::mpsc::Receiver<T>>,
}

impl<T> Default for Loaded<T> {
    fn default() -> Self {
        Self { value: None, pending: None }
    }
}

impl<T: Send + 'static> Loaded<T> {
    /// Reads before there is a window.
    pub fn start(read: fn() -> T) -> Self {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || sender.send(read()));
        Self { value: None, pending: Some(receiver) }
    }

    /// The last value stays until the new one is there.
    pub fn load(&mut self, ctx: &egui::Context, read: fn() -> T) {
        if self.pending.is_none() {
            let (sender, receiver) = std::sync::mpsc::channel();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = sender.send(read());
                ctx.request_repaint();
            });
            self.pending = Some(receiver);
        }
    }

    pub fn get(&mut self) -> Option<&T> {
        if let Some(value) = self.pending.as_ref().and_then(|p| p.try_recv().ok()) {
            self.value = Some(value);
            self.pending = None;
        }
        self.value.as_ref()
    }
}

/// Asks the widget's program to look whether the widget is on the Widgets board already.
fn check_for_board_widget() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe.with_file_name("winperfwidget-widget.exe")).arg("--check").spawn();
    }
}

pub fn run_dashboard_ui(initial_tab: Option<String>, smoke_secs: Option<u64>) {
    let client = match PipeClient::connect("dashboard", 10) {
        Ok(c) => c,
        Err(_) => return,
    };
    let gpu_extras = gpu_extras::GpuExtras::start();

    let icon = egui::IconData {
        rgba: include_bytes!("../../icons/icon_32x32.rgba").to_vec(),
        width: 32,
        height: 32,
    };
    let viewport = egui::ViewportBuilder::default()
        .with_title("Performance")
        .with_inner_size([1320.0, 860.0])
        .with_min_inner_size([960.0, 620.0])
        .with_icon(std::sync::Arc::new(icon))
        .with_decorations(true);

    window::run(viewport, move |ctx| {
        let waker = ctx.clone();
        client.set_waker(move || waker.request_repaint());
        // The background process that starts this one is not allowed to bring it to the front, for
        // example after a click on the widget.
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        Box::new(dashboard::DashboardApp::new(client, gpu_extras, initial_tab, smoke_secs))
    });
}
