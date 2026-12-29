use crate::config::{AppConfig, FlyoutCardKind};
use crate::format::{format_bytes, format_net_rate, format_rate_bytes, format_temp};
use crate::ipc::{ClientMsg, PipeClient, ServerMsg};
use crate::model::{HardwareInventory, HistoryPoint, HistoryRange, TelemetrySample};
use crate::ui::charts::draw_sparkline;
use crate::ui::theme::{apply_theme, card_frame, load_windows_fonts, with_alpha, ResolvedPalette};
use egui::{RichText, Sense, Vec2};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub struct FlyoutApp {
    client: PipeClient,
    inventory: HardwareInventory,
    config: AppConfig,
    latest: Option<TelemetrySample>,
    history: VecDeque<HistoryPoint>,
    range: HistoryRange,
    pinned: bool,
    had_focus: bool,
    opened_at: Instant,
    fonts_loaded: bool,
    last_font_choice: Option<crate::config::FontChoice>,
    smoke_exit_at: Option<Instant>,
    req_seq: u64,
    last_hist_poll: Instant,
    nvml: Option<crate::telemetry::nvml::NvmlReader>,
}

impl FlyoutApp {
    pub fn new(client: PipeClient, smoke_secs: Option<u64>) -> Self {
        let nvml = crate::telemetry::nvml::NvmlReader::try_new();
        Self {
            client,
            inventory: HardwareInventory::default(),
            config: AppConfig::default(),
            latest: None,
            history: VecDeque::with_capacity(120),
            range: HistoryRange::M1,
            pinned: false,
            had_focus: false,
            opened_at: Instant::now(),
            fonts_loaded: false,
            last_font_choice: None,
            smoke_exit_at: smoke_secs.map(|s| Instant::now() + Duration::from_secs(s)),
            req_seq: 1,
            last_hist_poll: Instant::now() - Duration::from_secs(5),
            nvml,
        }
    }

    pub fn request_snapshot(&self) {
        self.client.send(ClientMsg::RequestSnapshot);
    }

    fn drain_ipc(&mut self, ctx: &egui::Context) {
        while let Some(msg) = crate::ui::next_message(&self.client, ctx) {
            match msg {
                ServerMsg::Init {
                    inventory,
                    config,
                    latest,
                    ..
                } => {
                    let mut inv = *inventory;
                    crate::ui::enrich_inventory_with_nvml(self.nvml.as_ref(), &mut inv);
                    self.inventory = inv;
                    self.config = *config;
                    if let Some(mut s) = latest {
                        crate::ui::enrich_sample_with_nvml(self.nvml.as_ref(), &mut s);
                        self.history.push_back(HistoryPoint::from_sample(&s));
                        self.latest = Some(*s);
                    }
                    self.request_history();
                }
                ServerMsg::Sample(mut s) => {
                    crate::ui::enrich_sample_with_nvml(self.nvml.as_ref(), &mut s);
                    if self.range == HistoryRange::M1 {
                        self.history.push_back(HistoryPoint::from_sample(&s));
                        while self.history.len() > 60 {
                            self.history.pop_front();
                        }
                    }
                    self.latest = Some(*s);
                }
                ServerMsg::ConfigUpdated(cfg) => {
                    self.config = *cfg;
                }
                ServerMsg::HistoryResult { result, .. } => {
                    self.history = result.points.into_iter().collect();
                }
                ServerMsg::CloseFlyout => {
                    self.client.send(ClientMsg::FlyoutClosed);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                _ => {}
            }
        }
    }

    fn request_history(&mut self) {
        self.req_seq += 1;
        self.client.send(ClientMsg::QueryHistory {
            req_id: self.req_seq,
            range: self.range,
            from_ts: None,
            to_ts: None,
        });
        self.last_hist_poll = Instant::now();
    }

    fn open_dashboard(&self, ctx: &egui::Context, tab: Option<&str>) {
        self.client.send(ClientMsg::OpenDashboard {
            tab: tab.map(|s| s.to_string()),
        });
        if !self.pinned {
            self.client.send(ClientMsg::FlyoutClosed);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl eframe::App for FlyoutApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_ipc(ctx);

        if let Some(exit_at) = self.smoke_exit_at {
            if Instant::now() >= exit_at {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
        }

        if self.range != HistoryRange::M1 && self.last_hist_poll.elapsed() >= Duration::from_secs(3) {
            self.request_history();
        }

        // Close on Escape when unpinned
        if !self.pinned && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.client.send(ClientMsg::FlyoutClosed);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        // Auto-dismiss on blur unless Pinned
        let focused = ctx.input(|i| i.focused);
        if focused {
            self.had_focus = true;
        } else if self.had_focus
            && !self.pinned
            && self.smoke_exit_at.is_none()
            && self.opened_at.elapsed() > Duration::from_millis(350)
        {
            self.client.send(ClientMsg::FlyoutClosed);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        if !self.fonts_loaded || self.last_font_choice != Some(self.config.theme.font_family) {
            load_windows_fonts(ctx, self.config.theme.font_family);
            self.fonts_loaded = true;
            self.last_font_choice = Some(self.config.theme.font_family);
        }

        let default_sys = crate::model::SystemStateSample::default();
        let sys = self.latest.as_ref().map(|s| &s.system).unwrap_or(&default_sys);
        let palette = ResolvedPalette::from_config(
            &self.config,
            sys,
            self.config.theme.flyout_follow_apps_theme,
        );
        apply_theme(ctx, &self.config, &palette);

        // New data repaints through the pipe's waker. This only covers timeouts such as toasts.
        ctx.request_repaint_after(Duration::from_millis(1_000));

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(palette.bg_app)
                    .stroke(egui::Stroke::new(1.0_f32, palette.border))
                    .rounding(egui::Rounding::same(10.0))
                    .inner_margin(egui::Margin::same(12.0)),
            )
            .show(ctx, |ui| {
                // Header
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new("WinPerfWidget").size(15.0).strong().color(palette.text_primary));
                        let gpu_short = self
                            .inventory
                            .gpus
                            .first()
                            .map(|g| g.name.replace("NVIDIA GeForce ", ""))
                            .unwrap_or_default();
                        let cpu_short = self
                            .inventory
                            .cpu
                            .name
                            .replace("AMD ", "")
                            .replace("12-Core Processor", "")
                            .trim()
                            .to_string();
                        ui.label(
                            RichText::new(format!("{}  ·  {}", cpu_short, gpu_short))
                                .size(10.5)
                                .color(palette.text_secondary),
                        );
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Full View ↗").size(11.5).strong().color(palette.accent))
                                    .fill(with_alpha(palette.accent, if palette.is_dark { 0.18 } else { 0.10 })),
                            )
                            .clicked()
                        {
                            self.open_dashboard(ctx, None);
                        }
                        if ui
                            .button(RichText::new("⚙").size(13.0))
                            .on_hover_text("Customize")
                            .clicked()
                        {
                            self.open_dashboard(ctx, Some("customize"));
                        }
                        let pin_col = if self.pinned { palette.accent } else { palette.text_secondary };
                        if ui
                            .button(RichText::new(if self.pinned { "📌" } else { "📍" }).size(12.0).color(pin_col))
                            .on_hover_text(if self.pinned { "Pinned open" } else { "Pin flyout open" })
                            .clicked()
                        {
                            self.pinned = !self.pinned;
                        }
                    });
                });

                ui.add_space(6.0);

                // Quick range selector
                ui.horizontal(|ui| {
                    for r in [HistoryRange::M1, HistoryRange::M5, HistoryRange::M15, HistoryRange::H1] {
                        let sel = self.range == r;
                        if ui
                            .selectable_label(sel, RichText::new(r.label()).size(11.0))
                            .clicked()
                        {
                            self.range = r;
                            self.request_history();
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new("Click any card for full details")
                                .size(10.0)
                                .color(palette.text_secondary),
                        );
                    });
                });

                ui.add_space(8.0);

                // Cards list (scrollable)
                let cards = self.config.flyout.cards.clone();
                let mut open_tab: Option<&str> = None;

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for card in cards {
                            if !card.enabled {
                                continue;
                            }
                            match card.kind {
                                FlyoutCardKind::Cpu => {
                                    if self.draw_cpu_card(ui, &palette) {
                                        open_tab = Some("cpu");
                                    }
                                }
                                FlyoutCardKind::Memory => {
                                    if self.draw_mem_card(ui, &palette) {
                                        open_tab = Some("memory");
                                    }
                                }
                                FlyoutCardKind::Gpu => {
                                    if self.draw_gpu_card(ui, &palette) {
                                        open_tab = Some("gpu-0");
                                    }
                                }
                                FlyoutCardKind::Disks => {
                                    if let Some(t) = self.draw_disks_card(ui, &palette) {
                                        open_tab = Some(t);
                                    }
                                }
                                FlyoutCardKind::Network => {
                                    if self.draw_net_card(ui, &palette) {
                                        open_tab = Some("net-0");
                                    }
                                }
                                FlyoutCardKind::Processes => {
                                    if self.draw_procs_card(ui, &palette) {
                                        open_tab = Some("processes");
                                    }
                                }
                            }
                            ui.add_space(6.0);
                        }
                    });

                if let Some(tab) = open_tab {
                    self.open_dashboard(ctx, Some(tab));
                }
            });
    }
}

impl FlyoutApp {
    fn draw_cpu_card(&self, ui: &mut egui::Ui, palette: &ResolvedPalette) -> bool {
        let Some(s) = &self.latest else { return false; };
        let vals: Vec<f64> = self.history.iter().map(|p| p.cpu_pct as f64).collect();
        let resp = card_frame(palette).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("CPU").size(12.0).strong().color(palette.cpu));
                    ui.label(RichText::new(format!("{:.0}%", s.cpu.total_pct)).size(22.0).strong());
                    let pwr_part = s
                        .cpu
                        .package_power_w
                        .map(|w| format!(" · {:.0}W", w))
                        .unwrap_or_default();
                    ui.label(
                        RichText::new(format!(
                            "{:.2} GHz  ·  {} cores{}",
                            s.cpu.speed_ghz, self.inventory.cpu.cores, pwr_part
                        ))
                        .size(10.5)
                        .color(palette.text_secondary),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(190.0, 50.0), Sense::hover());
                    draw_sparkline(ui.painter(), r, &vals, 100.0, palette.cpu, palette.bg_elevated, with_alpha(palette.cpu, 0.5), 0.25);
                });
            });
        });
        ui.interact(resp.response.rect, ui.make_persistent_id("fo_cpu"), Sense::click()).clicked()
    }

    fn draw_mem_card(&self, ui: &mut egui::Ui, palette: &ResolvedPalette) -> bool {
        let Some(s) = &self.latest else { return false; };
        let vals: Vec<f64> = self.history.iter().map(|p| p.mem_pct as f64).collect();
        let resp = card_frame(palette).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Memory").size(12.0).strong().color(palette.memory));
                    ui.label(RichText::new(format!("{:.0}%", s.memory.used_pct)).size(22.0).strong());
                    ui.label(
                        RichText::new(format!(
                            "{} / {}",
                            format_bytes(s.memory.used_bytes),
                            format_bytes(s.memory.total_bytes)
                        ))
                        .size(10.5)
                        .color(palette.text_secondary),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(190.0, 50.0), Sense::hover());
                    draw_sparkline(ui.painter(), r, &vals, 100.0, palette.memory, palette.bg_elevated, with_alpha(palette.memory, 0.5), 0.25);
                });
            });
        });
        ui.interact(resp.response.rect, ui.make_persistent_id("fo_mem"), Sense::click()).clicked()
    }

    fn draw_gpu_card(&self, ui: &mut egui::Ui, palette: &ResolvedPalette) -> bool {
        let Some(s) = &self.latest else { return false; };
        let Some(g) = s.gpus.first() else { return false; };
        let vals: Vec<f64> = self.history.iter().map(|p| p.gpu_pct as f64).collect();
        let temp_txt = g
            .temp_c
            .map(|t| format_temp(t, self.config.telemetry.temp_unit))
            .unwrap_or_else(|| "--".to_string());
        let pwr_txt = g
            .power_w
            .map(|w| format!("{:.0}W", w))
            .unwrap_or_default();
        let resp = card_frame(palette).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("GPU 0").size(12.0).strong().color(palette.gpu));
                    ui.label(RichText::new(format!("{:.0}%  {}", g.util_pct, temp_txt)).size(20.0).strong());
                    ui.label(
                        RichText::new(format!(
                            "VRAM {}/{}  {}",
                            format_bytes(g.vram_used_bytes),
                            format_bytes(g.vram_total_bytes),
                            pwr_txt
                        ))
                        .size(10.5)
                        .color(palette.text_secondary),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(190.0, 50.0), Sense::hover());
                    draw_sparkline(ui.painter(), r, &vals, 100.0, palette.gpu, palette.bg_elevated, with_alpha(palette.gpu, 0.5), 0.25);
                });
            });
        });
        ui.interact(resp.response.rect, ui.make_persistent_id("fo_gpu"), Sense::click()).clicked()
    }

    fn draw_disks_card(&self, ui: &mut egui::Ui, palette: &ResolvedPalette) -> Option<&'static str> {
        let s = self.latest.as_ref()?;
        let resp = card_frame(palette).show(ui, |ui| {
            ui.label(RichText::new("Storage Drives").size(12.0).strong().color(palette.disk));
            ui.add_space(4.0);
            for d_inv in &self.inventory.disks {
                let d_s = s.disks.iter().find(|d| d.index == d_inv.index);
                let act = d_s.map(|d| d.active_pct).unwrap_or(0.0);
                let r_bps = d_s.map(|d| d.read_bps).unwrap_or(0.0);
                let w_bps = d_s.map(|d| d.write_bps).unwrap_or(0.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(d_inv.display_title()).size(11.5).strong());
                    ui.label(
                        RichText::new(format!(
                            "R: {}  W: {}",
                            format_rate_bytes(r_bps),
                            format_rate_bytes(w_bps)
                        ))
                        .size(10.5)
                        .color(palette.text_secondary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(format!("{:.0}%", act)).size(11.5).color(palette.disk));
                    });
                });
            }
        });
        if ui
            .interact(resp.response.rect, ui.make_persistent_id("fo_disk"), Sense::click())
            .clicked()
        {
            Some("disk-0")
        } else {
            None
        }
    }

    fn draw_net_card(&self, ui: &mut egui::Ui, palette: &ResolvedPalette) -> bool {
        let Some(s) = &self.latest else { return false; };
        let recv: f64 = s.network.iter().map(|n| n.recv_bps).sum();
        let send: f64 = s.network.iter().map(|n| n.send_bps).sum();
        let vals: Vec<f64> = self.history.iter().map(|p| p.net_recv_bps).collect();
        let ymax = vals.iter().copied().fold(10_000.0f64, f64::max) * 1.15;
        let resp = card_frame(palette).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Network").size(12.0).strong().color(palette.net_recv));
                    ui.label(
                        RichText::new(format!("↓ {}", format_net_rate(recv, self.config.telemetry.net_unit)))
                            .size(14.0)
                            .strong(),
                    );
                    ui.label(
                        RichText::new(format!("↑ {}", format_net_rate(send, self.config.telemetry.net_unit)))
                            .size(11.0)
                            .color(palette.net_send),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(190.0, 48.0), Sense::hover());
                    draw_sparkline(ui.painter(), r, &vals, ymax, palette.net_recv, palette.bg_elevated, with_alpha(palette.net_recv, 0.5), 0.22);
                });
            });
        });
        ui.interact(resp.response.rect, ui.make_persistent_id("fo_net"), Sense::click()).clicked()
    }

    fn draw_procs_card(&self, ui: &mut egui::Ui, palette: &ResolvedPalette) -> bool {
        let Some(s) = &self.latest else { return false; };
        let resp = card_frame(palette).show(ui, |ui| {
            ui.label(RichText::new("Top Processes").size(12.0).strong().color(palette.accent));
            ui.add_space(4.0);
            for p in s.top_processes.iter().take(5) {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&p.name).size(11.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(format_bytes(p.mem_bytes)).size(10.5).color(palette.text_secondary));
                        ui.label(RichText::new(format!("{:.1}%", p.cpu_pct)).size(11.0).color(palette.cpu));
                    });
                });
            }
        });
        ui.interact(resp.response.rect, ui.make_persistent_id("fo_procs"), Sense::click()).clicked()
    }
}
