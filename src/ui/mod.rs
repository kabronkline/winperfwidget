pub mod charts;
pub mod dashboard;
pub mod display_link;
pub mod flyout;
pub mod theme;
pub mod time_bar;
pub mod tpm;
pub mod views;

use crate::ipc::{PipeClient, ServerMsg};
use crate::model::{HardwareInventory, TelemetrySample};
use crate::telemetry::nvml::NvmlReader;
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

/// Enriches inventory GPU entries with live NVML driver/VRAM metadata inside the ephemeral UI process.
pub fn enrich_inventory_with_nvml(nvml: Option<&NvmlReader>, inv: &mut HardwareInventory) {
    let Some(reader) = nvml else {
        return;
    };
    let infos = reader.device_infos();
    for g in &mut inv.gpus {
        if let Some(n) = infos
            .iter()
            .find(|n| n.index == g.index)
            .or_else(|| if g.has_nvml { infos.first() } else { None })
        {
            if !n.driver_version.is_empty() {
                g.driver_version = n.driver_version.clone();
            }
            if n.vram_total_bytes > g.vram_total_bytes {
                g.vram_total_bytes = n.vram_total_bytes;
            }
            g.has_nvml = true;
        }
    }
}

/// Overlays full NVML telemetry (Watts, power limit, core clock, boost max, PCIe Gen/Width,
/// P-state, throttle reasons, slowdown/shutdown limits, fan RPM/%) onto an incoming daemon sample.
pub fn enrich_sample_with_nvml(nvml: Option<&NvmlReader>, sample: &mut TelemetrySample) {
    let Some(reader) = nvml else {
        return;
    };
    let samples = reader.sample_all();
    for g in &mut sample.gpus {
        if let Some(nv) = samples
            .iter()
            .find(|s| s.index == g.index)
            .or_else(|| samples.first())
        {
            g.util_pct = nv.util_pct;
            g.mem_ctrl_pct = nv.mem_ctrl_pct;
            if nv.vram_total_bytes > 0 {
                g.vram_used_bytes = nv.vram_used_bytes;
                g.vram_total_bytes = g.vram_total_bytes.max(nv.vram_total_bytes);
            }
            if nv.temp_c.is_some() {
                g.temp_c = nv.temp_c;
            }
            g.temp_slowdown_c = nv.temp_slowdown_c.or(g.temp_slowdown_c);
            g.temp_shutdown_c = nv.temp_shutdown_c.or(g.temp_shutdown_c);
            g.power_w = nv.power_w.or(g.power_w);
            g.power_limit_w = nv.power_limit_w.or(g.power_limit_w);
            g.core_clock_mhz = nv.core_clock_mhz.or(g.core_clock_mhz);
            g.mem_clock_mhz = nv.mem_clock_mhz.or(g.mem_clock_mhz);
            g.max_core_clock_mhz = nv.max_core_clock_mhz.or(g.max_core_clock_mhz);
            g.max_mem_clock_mhz = nv.max_mem_clock_mhz.or(g.max_mem_clock_mhz);
            g.fan_pct = nv.fan_pct.or(g.fan_pct);
            g.fan_rpm = nv.fan_rpm.or(g.fan_rpm);
            g.fan_count = nv.fan_count.or(g.fan_count);
            g.encoder_pct = nv.encoder_pct.or(g.encoder_pct);
            g.decoder_pct = nv.decoder_pct.or(g.decoder_pct);
            g.pcie_tx_kbps = nv.pcie_tx_kbps.or(g.pcie_tx_kbps);
            g.pcie_rx_kbps = nv.pcie_rx_kbps.or(g.pcie_rx_kbps);
            g.pcie_gen_cur = nv.pcie_gen_cur.or(g.pcie_gen_cur);
            g.pcie_gen_max = nv.pcie_gen_max.or(g.pcie_gen_max);
            g.pcie_width_cur = nv.pcie_width_cur.or(g.pcie_width_cur);
            g.pcie_width_max = nv.pcie_width_max.or(g.pcie_width_max);
            g.p_state = nv.p_state.clone().or_else(|| g.p_state.clone());
            if !nv.throttle_reasons.is_empty() {
                g.throttle_reasons = nv.throttle_reasons.clone();
            }
        }
    }
}

pub fn run_flyout_ui(smoke_secs: Option<u64>) {
    let client = match PipeClient::connect("flyout", 10) {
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

    let native_opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Performance")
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
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            client.set_waker(move || ctx.request_repaint());
            let app = flyout::FlyoutApp::new(client, smoke_secs);
            if buffered_init.is_some() {
                app.request_snapshot();
            }
            Ok(Box::new(app))
        }),
    );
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

    let icon = egui::IconData {
        rgba: include_bytes!("../../icons/icon_32x32.rgba").to_vec(),
        width: 32,
        height: 32,
    };
    let native_opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Performance")
            .with_inner_size([1320.0, 860.0])
            .with_min_inner_size([960.0, 620.0])
            .with_icon(std::sync::Arc::new(icon))
            .with_decorations(true),
        ..Default::default()
    };

    let _ = eframe::run_native(
        "WinPerfWidget Studio",
        native_opts,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            client.set_waker(move || ctx.request_repaint());
            // The background process that starts this one is not allowed to bring it to the front, for
            // example after a click on the widget.
            cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            Ok(Box::new(dashboard::DashboardApp::new(
                client,
                initial_tab,
                smoke_secs,
            )))
        }),
    );
}
