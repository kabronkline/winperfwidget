use crate::config::{app_data_dir, widget_added_path, AppConfig, CpuViewMode, FontChoice, THEME_PRESETS};
use crate::format::{format_bytes, format_net_rate, format_temp};
use crate::ipc::{ClientMsg, PipeClient, ServerMsg};
use crate::model::{
    HardwareInventory, HistoryPoint, HistoryQueryResult, HistoryRange, MonitorInfo, SpikeEvent,
    TelemetrySample,
};
use crate::ui::charts::draw_sparkline;
use crate::ui::display_link::{read_display_links, DisplayLink};
use crate::ui::gpu_extras::GpuExtras;
use crate::ui::theme::{apply_theme, load_windows_fonts, with_alpha, ResolvedPalette};
use crate::ui::time_bar::draw_time_bar;
use crate::ui::tpm::{read_tpm, TpmReport};
use crate::ui::{views, Loaded};
use egui::{Align2, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveTab {
    Overview,
    Cpu,
    Memory,
    Disk(u32),
    Network(usize),
    Gpu(u32),
    Sensors,
    HistoryCompare,
    Processes,
    Customize,
}

impl ActiveTab {
    pub fn from_slug(s: &str) -> Self {
        if s == "overview" {
            Self::Overview
        } else if s == "cpu" {
            Self::Cpu
        } else if s == "memory" {
            Self::Memory
        } else if let Some(rest) = s.strip_prefix("disk-") {
            Self::Disk(rest.parse().unwrap_or(0))
        } else if let Some(rest) = s.strip_prefix("net-") {
            Self::Network(rest.parse().unwrap_or(0))
        } else if let Some(rest) = s.strip_prefix("gpu-") {
            Self::Gpu(rest.parse().unwrap_or(0))
        } else if s == "sensors" {
            Self::Sensors
        } else if s == "history" {
            Self::HistoryCompare
        } else if s == "processes" {
            Self::Processes
        } else if s == "customize" {
            Self::Customize
        } else {
            Self::Cpu
        }
    }
}

pub struct DashboardApp {
    client: PipeClient,
    pub inventory: HardwareInventory,
    pub config: AppConfig,
    pub monitors: Vec<MonitorInfo>,
    pub latest: Option<TelemetrySample>,
    pub live_history: VecDeque<HistoryPoint>,
    pub queried: HistoryQueryResult,
    pub recent_spikes: Vec<SpikeEvent>,
    pub active_tab: ActiveTab,
    /// The page that was drawn last.
    shown_tab: Option<ActiveTab>,
    pub display_links: Loaded<Vec<DisplayLink>>,
    pub tpm: Loaded<TpmReport>,
    pub range: HistoryRange,
    pub zoom_from: Option<u64>,
    pub zoom_to: Option<u64>,
    pub paused: bool,
    pub sync_hover_idx: Option<usize>,

    // Per-view interactive state
    pub cpu_view_mode: CpuViewMode,
    pub cpu_show_kernel: bool,
    pub cpu_grid_cols: u32,
    pub cpu_focused_core: Option<usize>,
    pub mem_show_commit: bool,
    pub mem_show_cached: bool,
    pub gpu_engine_slots: [usize; 4], // 0=3D,1=Copy,2=VDec,3=VEnc,4=Compute,5=MemCtrl,6=Temp,7=Power,8=Fan
    pub compare_enabled: [bool; 8],
    pub compare_normalized: bool,
    pub overview_edit_mode: bool,
    pub proc_search: String,
    pub proc_sort_col: usize,
    pub proc_sort_desc: bool,
    pub customize_tab: usize,
    pub new_profile_name: String,
    pub status_toast: Option<(String, Instant)>,
    /// Windows 11 has the Widgets board, and it only takes widgets from installed packages.
    pub has_board_widget: bool,
    /// From when on the tip about the widget shows. Gone when it is closed or the widget is on the board.
    widget_tip_from: Option<Instant>,

    fonts_loaded: bool,
    last_font: Option<FontChoice>,
    req_seq: u64,
    last_query_at: Instant,
    smoke_exit_at: Option<Instant>,
    gpu_extras: GpuExtras,
}

impl DashboardApp {
    pub fn new(client: PipeClient, gpu_extras: GpuExtras, initial_tab: Option<String>, smoke_secs: Option<u64>) -> Self {
        let (active_tab, customize_tab) = if initial_tab.as_deref() == Some("about") {
            (ActiveTab::Customize, 6)
        } else {
            (
                initial_tab
                    .as_deref()
                    .map(ActiveTab::from_slug)
                    .unwrap_or(ActiveTab::Cpu),
                0,
            )
        };
        Self {
            client,
            inventory: HardwareInventory::default(),
            config: AppConfig::default(),
            monitors: Vec::new(),
            latest: None,
            live_history: VecDeque::with_capacity(120),
            queried: HistoryQueryResult::default(),
            recent_spikes: Vec::new(),
            active_tab,
            shown_tab: None,
            display_links: Loaded::default(),
            tpm: Loaded::default(),
            range: HistoryRange::M1,
            zoom_from: None,
            zoom_to: None,
            paused: false,
            sync_hover_idx: None,
            cpu_view_mode: CpuViewMode::LogicalGrid,
            cpu_show_kernel: false,
            cpu_grid_cols: 0,
            cpu_focused_core: None,
            mem_show_commit: true,
            mem_show_cached: false,
            gpu_engine_slots: [0, 1, 2, 3],
            compare_enabled: [true, true, true, true, false, false, false, false],
            compare_normalized: true,
            overview_edit_mode: false,
            proc_search: String::new(),
            proc_sort_col: 2,
            proc_sort_desc: true,
            customize_tab,
            new_profile_name: String::new(),
            status_toast: None,
            has_board_widget: false,
            widget_tip_from: None,
            fonts_loaded: false,
            last_font: None,
            req_seq: 1,
            last_query_at: Instant::now() - Duration::from_secs(10),
            smoke_exit_at: smoke_secs.map(|s| Instant::now() + Duration::from_secs(s)),
            gpu_extras,
        }
    }

    /// Adds the values of the graphics card that the background process does not send.
    fn complete(&mut self, sample: &mut TelemetrySample) {
        self.gpu_extras.add_limits(&mut self.inventory.gpus, sample);
        if matches!(self.active_tab, ActiveTab::Gpu(_) | ActiveTab::Sensors) {
            self.gpu_extras.add_details(&self.inventory.gpus, sample);
        }
    }

    pub fn send_config(&mut self) {
        self.client.send(ClientMsg::UpdateConfig(Box::new(self.config.clone())));
    }

    pub fn set_toast(&mut self, msg: impl Into<String>) {
        self.status_toast = Some((msg.into(), Instant::now()));
    }

    pub fn request_history(&mut self) {
        self.req_seq += 1;
        self.client.send(ClientMsg::QueryHistory {
            req_id: self.req_seq,
            range: self.range,
            from_ts: self.zoom_from,
            to_ts: self.zoom_to,
        });
        self.last_query_at = Instant::now();
    }

    pub fn export_window(&mut self, format: &str) {
        self.req_seq += 1;
        self.client.send(ClientMsg::ExportHistory {
            req_id: self.req_seq,
            range: self.range,
            from_ts: self.zoom_from,
            to_ts: self.zoom_to,
            format: format.to_string(),
        });
    }

    pub fn clear_history(&mut self) {
        self.client.send(ClientMsg::ClearHistory);
        self.live_history.clear();
        self.queried = HistoryQueryResult::default();
        self.recent_spikes.clear();
        self.set_toast("History cleared");
    }

    pub fn zoom_to(&mut self, from_ts: u64, to_ts: u64) {
        self.zoom_from = Some(from_ts);
        self.zoom_to = Some(to_ts);
        self.sync_hover_idx = None;
        self.request_history();
    }

    pub fn reset_zoom(&mut self) {
        self.zoom_from = None;
        self.zoom_to = None;
        self.sync_hover_idx = None;
        self.request_history();
    }

    fn drain_ipc(&mut self, ctx: &egui::Context) {
        while let Some(msg) = crate::ui::next_message(&self.client, ctx) {
            match msg {
                ServerMsg::Init {
                    inventory,
                    config,
                    monitors,
                    latest,
                    recent_spikes,
                    paused,
                    ..
                } => {
                    self.inventory = *inventory;
                    self.has_board_widget = self.inventory.os.build.parse::<u32>().is_ok_and(|b| b >= 22000)
                        && crate::telemetry::system_state::is_msix_packaged();
                    self.cpu_view_mode = config.charts.cpu_default_view;
                    self.cpu_show_kernel = config.charts.show_kernel_times;
                    self.cpu_grid_cols = config.charts.cpu_grid_cols;
                    self.config = *config;
                    if self.has_board_widget
                        && !self.config.dashboard.widget_tip_closed
                        && !widget_added_path(&app_data_dir()).exists()
                    {
                        // An older version may have added the widget. The answer comes well before the tip.
                        crate::ui::check_for_board_widget();
                        self.widget_tip_from = Some(Instant::now() + Duration::from_secs(2));
                    }
                    self.monitors = monitors;
                    self.recent_spikes = recent_spikes;
                    self.paused = paused;
                    if let Some(mut s) = latest {
                        self.complete(&mut s);
                        self.live_history.push_back(HistoryPoint::from_sample(&s));
                        self.latest = Some(*s);
                    }
                    self.request_history();
                }
                ServerMsg::Sample(mut s) => {
                    self.complete(&mut s);
                    let pt = HistoryPoint::from_sample(&s);
                    self.live_history.push_back(pt.clone());
                    while self.live_history.len() > 60 {
                        self.live_history.pop_front();
                    }
                    if self.range == HistoryRange::M1 && self.zoom_from.is_none() && !self.paused {
                        self.queried.points.push(pt);
                        while self.queried.points.len() > 62 {
                            self.queried.points.remove(0);
                        }
                    }
                    self.latest = Some(*s);
                }
                ServerMsg::ConfigUpdated(cfg) => {
                    self.config = *cfg;
                }
                ServerMsg::PausedChanged(p) => {
                    self.paused = p;
                }
                ServerMsg::HistoryResult { result, .. } => {
                    self.recent_spikes = result.spikes.iter().rev().take(40).cloned().collect();
                    self.queried = *result;
                }
                ServerMsg::ExportResult { format, content, .. } => {
                    let ext = if format == "json" { "json" } else { "csv" };
                    if let Some(path) = rfd::FileDialog::new()
                        .set_file_name(format!("winperf-history-{}.{}", self.range.label(), ext))
                        .add_filter(ext.to_uppercase(), &[ext])
                        .save_file()
                    {
                        match std::fs::write(&path, content) {
                            Ok(_) => self.set_toast(format!("Exported {}", path.display())),
                            Err(e) => self.set_toast(format!("Export error: {}", e)),
                        }
                    }
                }
                ServerMsg::NavigateTab(tab) => {
                    match tab.as_deref() {
                        Some("about") => {
                            self.active_tab = ActiveTab::Customize;
                            self.customize_tab = 6;
                        }
                        Some(slug) => self.active_tab = ActiveTab::from_slug(slug),
                        None => {}
                    }
                    // The request comes from elsewhere, so this window may be covered or minimized.
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                ServerMsg::CloseFlyout => {}
            }
        }
    }

    pub fn active_points(&self) -> &[HistoryPoint] {
        &self.queried.points
    }
}

impl crate::ui::window::Page for DashboardApp {
    fn update(&mut self, ctx: &egui::Context) {
        self.drain_ipc(ctx);

        // Keyboard shortcuts (ignored while typing inside text inputs)
        if !ctx.wants_keyboard_input() {
            let (toggle_pause, export_csv, open_cust, open_about, tab_key) = ctx.input(|i| {
                let ctrl = i.modifiers.ctrl || i.modifiers.command;
                let tp = i.key_pressed(egui::Key::Space);
                let ex = ctrl && i.key_pressed(egui::Key::E);
                let oc = ctrl && i.key_pressed(egui::Key::Comma);
                let oa = i.key_pressed(egui::Key::F1);
                let tk = if ctrl {
                    [
                        (egui::Key::Num1, ActiveTab::Overview),
                        (egui::Key::Num2, ActiveTab::Cpu),
                        (egui::Key::Num3, ActiveTab::Memory),
                        (egui::Key::Num4, ActiveTab::Disk(0)),
                        (egui::Key::Num5, ActiveTab::Network(0)),
                        (egui::Key::Num6, ActiveTab::Gpu(0)),
                        (egui::Key::Num7, ActiveTab::Sensors),
                        (egui::Key::Num8, ActiveTab::HistoryCompare),
                        (egui::Key::Num9, ActiveTab::Processes),
                    ]
                    .into_iter()
                    .find(|(k, _)| i.key_pressed(*k))
                    .map(|(_, t)| t)
                } else {
                    None
                };
                (tp, ex, oc, oa, tk)
            });
            if toggle_pause {
                self.paused = !self.paused;
                self.client.send(ClientMsg::SetPaused(self.paused));
            }
            if export_csv {
                self.export_window("csv");
            }
            if open_cust {
                self.active_tab = ActiveTab::Customize;
            }
            if open_about {
                self.active_tab = ActiveTab::Customize;
                self.customize_tab = 6;
            }
            if let Some(t) = tab_key {
                self.active_tab = t;
            }
        }

        if let Some(exit_at) = self.smoke_exit_at {
            if Instant::now() >= exit_at {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
        }

        // Refresh aggregated history periodically
        if !self.paused && self.zoom_from.is_none() {
            let interval = match self.range {
                HistoryRange::M1 => Duration::from_secs(5),
                HistoryRange::M5 => Duration::from_secs(3),
                _ => Duration::from_secs(5),
            };
            if self.last_query_at.elapsed() >= interval {
                self.request_history();
            }
        }

        if !self.fonts_loaded || self.last_font != Some(self.config.theme.font_family) {
            load_windows_fonts(ctx, self.config.theme.font_family);
            self.fonts_loaded = true;
            self.last_font = Some(self.config.theme.font_family);
        }

        let default_sys = crate::model::SystemStateSample::default();
        let sys = self.latest.as_ref().map(|s| &s.system).unwrap_or(&default_sys);
        let palette = ResolvedPalette::from_config(&self.config, sys, true);
        apply_theme(ctx, &self.config, &palette);

        // New data repaints through the pipe's waker. This only covers timeouts such as toasts.
        ctx.request_repaint_after(Duration::from_millis(1_000));

        // Top Bar
        egui::TopBottomPanel::top("top_bar")
            .exact_height(46.0)
            .frame(
                egui::Frame::none()
                    .fill(palette.bg_surface)
                    .stroke(Stroke::new(1.0_f32, palette.border))
                    .inner_margin(egui::Margin::symmetric(14.0, 6.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    let toggle_lbl = if self.config.dashboard.sidebar_collapsed { "☰" } else { "◧" };
                    if ui
                        .button(RichText::new(toggle_lbl).size(14.0))
                        .on_hover_text("Toggle sidebar")
                        .clicked()
                    {
                        self.config.dashboard.sidebar_collapsed = !self.config.dashboard.sidebar_collapsed;
                        self.send_config();
                    }
                    ui.add_space(6.0);
                    ui.label(RichText::new("Performance").size(16.0).strong());
                    ui.add_space(8.0);
                    let status_col = if self.paused { palette.warn } else { palette.disk };
                    let status_txt = if self.paused { "● Paused" } else { "● Live" };
                    ui.label(RichText::new(status_txt).size(11.5).color(status_col));

                    if let Some((ref msg, ts)) = self.status_toast.clone() {
                        if ts.elapsed() < Duration::from_secs(4) {
                            ui.add_space(12.0);
                            ui.label(RichText::new(msg).size(11.5).color(palette.accent));
                        } else {
                            self.status_toast = None;
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let is_cust = self.active_tab == ActiveTab::Customize;
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("⚙ Customize")
                                        .size(12.0)
                                        .color(if is_cust { palette.accent } else { palette.text_primary }),
                                )
                                .fill(if is_cust {
                                    with_alpha(palette.accent, 0.16)
                                } else {
                                    palette.bg_elevated
                                }),
                            )
                            .clicked()
                        {
                            self.active_tab = ActiveTab::Customize;
                        }

                        // Quick Theme switcher
                        let mut next_preset = None;
                        egui::ComboBox::from_id_salt("quick_theme")
                            .width(136.0)
                            .selected_text(
                                THEME_PRESETS
                                    .iter()
                                    .find(|p| p.id == self.config.theme.preset_id)
                                    .map(|p| p.name)
                                    .unwrap_or("Theme"),
                            )
                            .show_ui(ui, |ui| {
                                for p in THEME_PRESETS {
                                    if ui
                                        .selectable_label(self.config.theme.preset_id == p.id, p.name)
                                        .clicked()
                                    {
                                        next_preset = Some(p.id);
                                    }
                                }
                            });
                        if let Some(pid) = next_preset {
                            self.config.apply_preset(pid);
                            self.send_config();
                        }

                        // Quick Polling Rate selector
                        let mut next_ms = None;
                        egui::ComboBox::from_id_salt("quick_rate")
                            .width(68.0)
                            .selected_text(format!("{}ms", self.config.telemetry.poll_interval_ms))
                            .show_ui(ui, |ui| {
                                for ms in [500u32, 1000, 2000, 5000] {
                                    if ui
                                        .selectable_label(
                                            self.config.telemetry.poll_interval_ms == ms,
                                            if ms == 1000 { "1s".to_string() } else { format!("{}ms", ms) },
                                        )
                                        .clicked()
                                    {
                                        next_ms = Some(ms);
                                    }
                                }
                            });
                        if let Some(ms) = next_ms {
                            self.config.telemetry.poll_interval_ms = ms;
                            self.send_config();
                        }
                    });
                });
            });

        if self.widget_tip_from.is_some()
            && (self.config.dashboard.widget_tip_closed || widget_added_path(&app_data_dir()).exists())
        {
            self.widget_tip_from = None;
        }
        if self.widget_tip_from.is_some_and(|from| Instant::now() >= from) {
            egui::TopBottomPanel::top("widget_tip")
                .frame(
                    egui::Frame::none()
                        .fill(palette.bg_elevated)
                        .stroke(Stroke::new(1.0_f32, palette.border))
                        .inner_margin(egui::Margin::symmetric(14.0, 8.0)),
                )
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        views::customize::draw_widget_tip(ui, &palette);
                        if ui.button("Close").clicked() {
                            self.config.dashboard.widget_tip_closed = true;
                            self.send_config();
                        }
                    });
                });
        }

        // Left Sidebar (modeled after ref.png!)
        let sidebar_w = if self.config.dashboard.sidebar_collapsed { 56.0 } else { 238.0 };
        egui::SidePanel::left("perf_sidebar")
            .exact_width(sidebar_w)
            .resizable(false)
            .frame(
                egui::Frame::none()
                    .fill(palette.bg_app)
                    .stroke(Stroke::new(1.0_f32, palette.border))
                    .inner_margin(egui::Margin::symmetric(8.0, 8.0)),
            )
            .show(ctx, |ui| {
                self.draw_sidebar(ui, &palette);
            });

        // Main Content Area
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(palette.bg_surface)
                    .inner_margin(egui::Margin::symmetric(20.0, 14.0)),
            )
            .show(ctx, |ui| {
                // Global TimeRangeBar on chart views
                let show_time_bar = matches!(
                    self.active_tab,
                    ActiveTab::Cpu
                        | ActiveTab::Memory
                        | ActiveTab::Disk(_)
                        | ActiveTab::Network(_)
                        | ActiveTab::Gpu(_)
                        | ActiveTab::HistoryCompare
                );
                if show_time_bar {
                    let stat_pair = match self.active_tab {
                        ActiveTab::Cpu => Some((&self.queried.cpu_stats, "%")),
                        ActiveTab::Memory => Some((&self.queried.mem_stats, "%")),
                        ActiveTab::Gpu(_) => Some((&self.queried.gpu_stats, "%")),
                        _ => None,
                    };
                    let act = draw_time_bar(
                        ui,
                        &palette,
                        self.range,
                        self.zoom_from.is_some(),
                        self.paused,
                        &self.queried.tier,
                        stat_pair,
                        self.config.charts.show_stats_badges,
                    );
                    if let Some(r) = act.range_changed {
                        self.range = r;
                        self.zoom_from = None;
                        self.zoom_to = None;
                        self.sync_hover_idx = None;
                        self.request_history();
                    }
                    if act.reset_zoom {
                        self.reset_zoom();
                    }
                    if act.toggle_pause {
                        self.paused = !self.paused;
                        self.client.send(ClientMsg::SetPaused(self.paused));
                    }
                    if let Some(fmt) = act.export_format {
                        self.export_window(fmt);
                    }
                    ui.add_space(10.0);
                }

                // Read when the page opens and when the user comes back to the window, not in between.
                let is_new = self.shown_tab.as_ref() != Some(&self.active_tab);
                if is_new || ctx.input(|i| i.events.contains(&egui::Event::WindowFocused(true))) {
                    self.shown_tab = Some(self.active_tab.clone());
                    if let Some(mut latest) = self.latest.take() {
                        self.complete(&mut latest);
                        self.latest = Some(latest);
                    }
                    match self.active_tab {
                        ActiveTab::Gpu(_) => self.display_links.load(ctx, read_display_links),
                        ActiveTab::Sensors => self.tpm.load(ctx, read_tpm),
                        _ => {}
                    }
                }

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.active_tab.clone() {
                        ActiveTab::Overview => views::overview::draw(self, ui, &palette),
                        ActiveTab::Cpu => views::cpu::draw(self, ui, &palette),
                        ActiveTab::Memory => views::memory::draw(self, ui, &palette),
                        ActiveTab::Disk(idx) => views::disk::draw(self, ui, &palette, idx),
                        ActiveTab::Network(idx) => views::network::draw(self, ui, &palette, idx),
                        ActiveTab::Gpu(idx) => views::gpu::draw(self, ui, &palette, idx),
                        ActiveTab::Sensors => views::sensors::draw(self, ui, &palette),
                        ActiveTab::HistoryCompare => views::history_compare::draw(self, ui, &palette),
                        ActiveTab::Processes => views::processes::draw(self, ui, &palette),
                        ActiveTab::Customize => views::customize::draw(self, ui, &palette),
                    });
            });
    }
}

impl DashboardApp {
    fn draw_sidebar(&mut self, ui: &mut egui::Ui, palette: &ResolvedPalette) {
        let collapsed = self.config.dashboard.sidebar_collapsed;
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;

            let cpu_vals: Vec<f64> = self.live_history.iter().map(|p| p.cpu_pct as f64).collect();
            let mem_vals: Vec<f64> = self.live_history.iter().map(|p| p.mem_pct as f64).collect();
            let gpu_vals: Vec<f64> = self.live_history.iter().map(|p| p.gpu_pct as f64).collect();
            let net_vals: Vec<f64> = self.live_history.iter().map(|p| p.net_recv_bps).collect();
            let net_max = net_vals.iter().copied().fold(10_000.0f64, f64::max) * 1.15;

            let hidden = self.config.dashboard.sidebar_hidden.clone();

            // Overview pill
            if !hidden.contains(&"overview".to_string()) {
                self.sidebar_simple_item(ui, palette, ActiveTab::Overview, "▦", "Overview", collapsed);
            }

            // CPU card (exact ref.png thumbnail style!)
            if !hidden.contains(&"cpu".to_string()) {
                let sub = self
                    .latest
                    .as_ref()
                    .map(|s| format!("{:.0}% {:.2} GHz", s.cpu.total_pct, s.cpu.speed_ghz))
                    .unwrap_or_else(|| "--".into());
                self.sidebar_metric_card(ui, palette, ActiveTab::Cpu, "CPU", &sub, None, &cpu_vals, 100.0, palette.cpu, collapsed);
            }

            // Memory card
            if !hidden.contains(&"memory".to_string()) {
                let sub = self
                    .latest
                    .as_ref()
                    .map(|s| {
                        format!(
                            "{:.1}/{:.1} GB ({:.0}%)",
                            s.memory.used_bytes as f64 / 1073741824.0,
                            s.memory.total_bytes as f64 / 1073741824.0,
                            s.memory.used_pct
                        )
                    })
                    .unwrap_or_else(|| "--".into());
                self.sidebar_metric_card(ui, palette, ActiveTab::Memory, "Memory", &sub, None, &mem_vals, 100.0, palette.memory, collapsed);
            }

            // Dynamic Disks
            if !hidden.contains(&"disks".to_string()) {
                for d in self.inventory.disks.clone() {
                    let vals: Vec<f64> = self
                        .live_history
                        .iter()
                        .map(|p| p.disk_active(d.index) as f64)
                        .collect();
                    let act = self
                        .latest
                        .as_ref()
                        .and_then(|s| s.disks.iter().find(|ds| ds.index == d.index))
                        .map(|ds| ds.active_pct)
                        .unwrap_or(0.0);
                    let sub = format!("{:.0}%", act);
                    self.sidebar_metric_card(
                        ui,
                        palette,
                        ActiveTab::Disk(d.index),
                        &d.display_title(),
                        &sub,
                        Some(&d.media_type),
                        &vals,
                        100.0,
                        palette.disk,
                        collapsed,
                    );
                }
            }

            // Dynamic Network adapters
            if !hidden.contains(&"network".to_string()) {
                for (i, n) in self.inventory.network.clone().iter().enumerate() {
                    let ns = self.latest.as_ref().and_then(|s| s.network.iter().find(|x| x.id == n.id));
                    let sub = ns
                        .map(|x| {
                            format!(
                                "S: {} R: {}",
                                format_net_rate(x.send_bps, self.config.telemetry.net_unit),
                                format_net_rate(x.recv_bps, self.config.telemetry.net_unit)
                            )
                        })
                        .unwrap_or_else(|| "S: 0 R: 0".into());
                    self.sidebar_metric_card(
                        ui,
                        palette,
                        ActiveTab::Network(i),
                        &n.name,
                        &sub,
                        Some(&n.adapter_type),
                        &net_vals,
                        net_max,
                        palette.net_recv,
                        collapsed,
                    );
                }
            }

            // Dynamic GPUs
            if !hidden.contains(&"gpus".to_string()) {
                for g in self.inventory.gpus.clone() {
                    let gs = self.latest.as_ref().and_then(|s| s.gpus.iter().find(|x| x.index == g.index));
                    let sub = gs
                        .map(|x| {
                            let t = x
                                .temp_c
                                .map(|c| format!(" ({})", format_temp(c, self.config.telemetry.temp_unit)))
                                .unwrap_or_default();
                            format!("{:.0}%{}", x.util_pct, t)
                        })
                        .unwrap_or_else(|| "--".into());
                    self.sidebar_metric_card(
                        ui,
                        palette,
                        ActiveTab::Gpu(g.index),
                        &format!("GPU {}", g.index),
                        &sub,
                        Some(&g.name),
                        &gpu_vals,
                        100.0,
                        palette.gpu,
                        collapsed,
                    );
                }
            }

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(4.0);

            if !hidden.contains(&"sensors".to_string()) {
                self.sidebar_simple_item(ui, palette, ActiveTab::Sensors, "◈", "Sensors & Firmware", collapsed);
            }
            if !hidden.contains(&"history".to_string()) {
                self.sidebar_simple_item(ui, palette, ActiveTab::HistoryCompare, "◷", "History & Compare", collapsed);
            }
            if !hidden.contains(&"processes".to_string()) {
                self.sidebar_simple_item(ui, palette, ActiveTab::Processes, "≡", "Processes", collapsed);
            }
            self.sidebar_simple_item(ui, palette, ActiveTab::Customize, "⚙", "Customize", collapsed);

            // Hardware quick footer when expanded
            if !collapsed && !self.inventory.os.caption.is_empty() {
                ui.add_space(12.0);
                ui.label(
                    RichText::new(format!("{} {}", self.inventory.os.caption, self.inventory.os.version))
                        .size(10.0)
                        .color(palette.text_secondary),
                );
                let _ = format_bytes;
            }
        });
    }

    fn sidebar_simple_item(
        &mut self,
        ui: &mut egui::Ui,
        palette: &ResolvedPalette,
        tab: ActiveTab,
        icon: &str,
        label: &str,
        collapsed: bool,
    ) {
        let selected = self.active_tab == tab;
        let fill = if selected {
            palette.bg_surface
        } else {
            egui::Color32::TRANSPARENT
        };
        let stroke = if selected {
            Stroke::new(1.2_f32, palette.text_primary)
        } else {
            Stroke::NONE
        };
        let h = 34.0;
        let w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
        if resp.hovered() && !selected {
            ui.painter().rect_filled(rect, 6.0, with_alpha(palette.accent, 0.09));
        }
        ui.painter().rect_filled(rect, 6.0, fill);
        if selected {
            ui.painter().rect_stroke(rect, 6.0, stroke);
        }
        if collapsed {
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                icon,
                FontId::proportional(14.0),
                if selected { palette.accent } else { palette.text_primary },
            );
            resp.clone().on_hover_text(label);
        } else {
            ui.painter().text(
                Pos2::new(rect.left() + 12.0, rect.center().y),
                Align2::LEFT_CENTER,
                format!("{}   {}", icon, label),
                FontId::proportional(12.5),
                if selected { palette.text_primary } else { palette.text_secondary },
            );
            if resp.clicked() {
                self.active_tab = tab;
            }
            return;
        }
        if resp.clicked() {
            self.active_tab = tab;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn sidebar_metric_card(
        &mut self,
        ui: &mut egui::Ui,
        palette: &ResolvedPalette,
        tab: ActiveTab,
        title: &str,
        subtitle: &str,
        middle_line: Option<&str>,
        values: &[f64],
        y_max: f64,
        color: egui::Color32,
        collapsed: bool,
    ) {
        let selected = self.active_tab == tab;
        let h = if collapsed { 36.0 } else { 58.0 };
        let w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());

        let bg = if selected {
            palette.bg_surface
        } else if resp.hovered() {
            with_alpha(palette.bg_surface, 0.72)
        } else {
            egui::Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, 6.0, bg);
        if selected {
            ui.painter().rect_stroke(rect, 6.0, Stroke::new(1.25_f32, palette.text_primary));
        }

        if collapsed {
            let spark_r = Rect::from_center_size(rect.center(), Vec2::new(32.0, 22.0));
            draw_sparkline(ui.painter(), spark_r, values, y_max, color, palette.bg_surface, with_alpha(color, 0.6), 0.25);
            resp.clone().on_hover_text(format!("{}\n{}", title, subtitle));
        } else {
            let spark_r = Rect::from_min_size(Pos2::new(rect.left() + 8.0, rect.top() + 8.0), Vec2::new(62.0, 42.0));
            draw_sparkline(ui.painter(), spark_r, values, y_max, color, palette.bg_surface, with_alpha(color, 0.65), 0.24);

            let tx = spark_r.right() + 9.0;
            let clip = ui.painter().with_clip_rect(Rect::from_min_max(Pos2::new(tx, rect.top()), rect.max));
            let y0 = if middle_line.is_some() { rect.top() + 9.0 } else { rect.top() + 13.0 };
            clip.text(
                Pos2::new(tx, y0),
                Align2::LEFT_TOP,
                title,
                FontId::proportional(13.0),
                palette.text_primary,
            );
            if let Some(mid) = middle_line {
                let short = if mid.len() > 22 { format!("{}…", &mid[..21]) } else { mid.to_string() };
                clip.text(
                    Pos2::new(tx, rect.top() + 26.0),
                    Align2::LEFT_TOP,
                    short,
                    FontId::proportional(10.0),
                    palette.text_secondary,
                );
                clip.text(
                    Pos2::new(tx, rect.top() + 40.0),
                    Align2::LEFT_TOP,
                    subtitle,
                    FontId::proportional(10.5),
                    palette.text_secondary,
                );
            } else {
                clip.text(
                    Pos2::new(tx, rect.top() + 31.0),
                    Align2::LEFT_TOP,
                    subtitle,
                    FontId::proportional(10.5),
                    palette.text_secondary,
                );
            }
        }

        if resp.clicked() {
            self.active_tab = tab;
        }
    }
}
