use crate::config::OverviewCardKind;
use crate::format::{format_bytes, format_net_rate, format_rate_bytes, format_temp, format_time_hhmmss};
use crate::ui::charts::draw_sparkline;
use crate::ui::dashboard::{ActiveTab, DashboardApp};
use crate::ui::theme::{card_frame, with_alpha, ResolvedPalette};
use egui::{Align, Align2, Color32, FontId, Layout, Pos2, RichText, Sense, Vec2};

pub fn draw(app: &mut DashboardApp, ui: &mut egui::Ui, palette: &ResolvedPalette) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Overview").size(26.0).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let lbl = if app.overview_edit_mode { "Done Editing" } else { "Edit Layout" };
            if ui.button(RichText::new(lbl).size(12.0)).clicked() {
                app.overview_edit_mode = !app.overview_edit_mode;
                if !app.overview_edit_mode {
                    app.send_config();
                }
            }
        });
    });

    ui.add_space(10.0);

    if app.overview_edit_mode {
        card_frame(palette).show(ui, |ui| {
            ui.label(RichText::new("Customize Overview Cards (toggle, reorder, or change column width 1–3)").size(12.0).strong());
            ui.add_space(6.0);
            let len = app.config.dashboard.overview_cards.len();
            let mut move_op: Option<(usize, usize)> = None;
            let mut changed = false;
            for i in 0..len {
                let c = &mut app.config.dashboard.overview_cards[i];
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut c.enabled, c.kind.label()).changed() {
                        changed = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button(format!("{}x", c.span)).clicked() {
                            c.span = (c.span % 3) + 1;
                            changed = true;
                        }
                        if i + 1 < len && ui.small_button("↓").clicked() {
                            move_op = Some((i, i + 1));
                        }
                        if i > 0 && ui.small_button("↑").clicked() {
                            move_op = Some((i, i - 1));
                        }
                    });
                });
            }
            if let Some((a, b)) = move_op {
                app.config.dashboard.overview_cards.swap(a, b);
                changed = true;
            }
            if changed {
                app.send_config();
            }
        });
        ui.add_space(12.0);
    }

    let cards: Vec<_> = app
        .config
        .dashboard
        .overview_cards
        .iter()
        .filter(|c| c.enabled)
        .cloned()
        .collect();

    // Three columns, or fewer where they would get too narrow, as with a large interface scale.
    let total_w = ui.available_width();
    let gap = 10.0;
    let cols = ((total_w + gap) / (200.0 + gap)).clamp(1.0, 3.0) as u8;
    let col_w = (total_w - gap * (cols - 1) as f32) / cols as f32;

    // Pack cards into bento rows
    let mut idx = 0;
    let mut nav_to: Option<ActiveTab> = None;
    while idx < cards.len() {
        let mut row_cards = Vec::new();
        let mut used_cols = 0u8;
        while idx < cards.len() {
            let span = cards[idx].span.clamp(1, cols);
            if !row_cards.is_empty() && used_cols + span > cols {
                break;
            }
            row_cards.push((cards[idx].kind, span));
            used_cols += span;
            idx += 1;
            if used_cols >= cols {
                break;
            }
        }

        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (kind, span) in row_cards {
                let w = col_w * span as f32 + gap * (span as f32 - 1.0);
                // Without a layout of its own, the card would take over the one of the row and put
                // its lines side by side.
                ui.allocate_ui_with_layout(Vec2::new(w, 152.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(w);
                    if let Some(t) = draw_bento_card(app, ui, palette, kind) {
                        nav_to = Some(t);
                    }
                });
            }
        });
        ui.add_space(gap);
    }

    if let Some(t) = nav_to {
        app.active_tab = t;
    }
}

fn draw_bento_card(
    app: &DashboardApp,
    ui: &mut egui::Ui,
    palette: &ResolvedPalette,
    kind: OverviewCardKind,
) -> Option<ActiveTab> {
    let mut nav = None;
    let cpu_vals: Vec<f64> = app.live_history.iter().map(|p| p.cpu_pct as f64).collect();
    let mem_vals: Vec<f64> = app.live_history.iter().map(|p| p.mem_pct as f64).collect();
    let gpu_vals: Vec<f64> = app.live_history.iter().map(|p| p.gpu_pct as f64).collect();

    let resp = card_frame(palette).show(ui, |ui| {
        ui.set_min_height(126.0);
        ui.set_width(ui.available_width());
        match kind {
            OverviewCardKind::CpuSummary => {
                ui.label(RichText::new("CPU").size(12.0).strong().color(palette.cpu));
                if let Some(s) = &app.latest {
                    ui.label(RichText::new(format!("{:.0}%  {:.2} GHz", s.cpu.total_pct, s.cpu.speed_ghz)).size(20.0).strong());
                }
                let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 64.0), Sense::hover());
                draw_sparkline(ui.painter(), r, &cpu_vals, 100.0, palette.cpu, palette.bg_elevated, with_alpha(palette.cpu, 0.5), 0.24);
                nav = Some(ActiveTab::Cpu);
            }
            OverviewCardKind::MemoryComposition => {
                ui.label(RichText::new("Memory").size(12.0).strong().color(palette.memory));
                if let Some(s) = &app.latest {
                    ui.label(RichText::new(format!("{:.0}%  ({}/{})", s.memory.used_pct, format_bytes(s.memory.used_bytes), format_bytes(s.memory.total_bytes))).size(17.0).strong());
                }
                let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 64.0), Sense::hover());
                draw_sparkline(ui.painter(), r, &mem_vals, 100.0, palette.memory, palette.bg_elevated, with_alpha(palette.memory, 0.5), 0.24);
                nav = Some(ActiveTab::Memory);
            }
            OverviewCardKind::GpuThermalsPower => {
                ui.label(RichText::new("GPU 0").size(12.0).strong().color(palette.gpu));
                if let Some(g) = app.latest.as_ref().and_then(|s| s.gpus.first()) {
                    let temp = g.temp_c.map(|t| format_temp(t, app.config.telemetry.temp_unit)).unwrap_or_default();
                    let pwr = g.power_w.map(|p| format!("{:.0}W", p)).unwrap_or_default();
                    ui.label(RichText::new(format!("{:.0}%  {}  {}", g.util_pct, temp, pwr)).size(19.0).strong());
                }
                let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 64.0), Sense::hover());
                draw_sparkline(ui.painter(), r, &gpu_vals, 100.0, palette.gpu, palette.bg_elevated, with_alpha(palette.gpu, 0.5), 0.24);
                nav = Some(ActiveTab::Gpu(0));
            }
            OverviewCardKind::CpuCoreMatrix => {
                ui.label(RichText::new("CPU Logical Processors").size(12.0).strong().color(palette.cpu));
                ui.add_space(4.0);
                if let Some(s) = &app.latest {
                    let n = s.cpu.cores_pct.len().max(1);
                    let cols = if n >= 24 { 6 } else { 4 };
                    let rows = (n + cols - 1) / cols;
                    let gap = 4.0;
                    ui.spacing_mut().item_spacing = Vec2::splat(gap);
                    let cw = ((ui.available_width() - gap * (cols - 1) as f32) / cols as f32).max(20.0);
                    let ch = ((92.0 - gap * (rows - 1) as f32) / rows as f32).max(16.0);
                    for r in 0..rows {
                        ui.horizontal(|ui| {
                            for c in 0..cols {
                                let i = r * cols + c;
                                if i >= n { continue; }
                                let v = s.cpu.cores_pct[i];
                                let (rect, _) = ui.allocate_exact_size(Vec2::new(cw, ch), Sense::hover());
                                let bg = with_alpha(palette.cpu, 0.12 + (v / 100.0) * 0.72);
                                ui.painter().rect_filled(rect, 3.0, bg);
                                ui.painter().text(
                                    rect.center(),
                                    Align2::CENTER_CENTER,
                                    format!("{:.0}%", v),
                                    FontId::proportional(10.0),
                                    if v > 60.0 { Color32::WHITE } else { palette.text_primary },
                                );
                            }
                        });
                    }
                }
                nav = Some(ActiveTab::Cpu);
            }
            OverviewCardKind::StorageIo => {
                ui.label(RichText::new("Storage Drives").size(12.0).strong().color(palette.disk));
                ui.add_space(4.0);
                if let Some(s) = &app.latest {
                    for d in &app.inventory.disks {
                        let ds = s.disks.iter().find(|x| x.index == d.index);
                        let rates = format!(
                            "(R: {} / W: {})",
                            format_rate_bytes(ds.map(|x| x.read_bps).unwrap_or(0.0)),
                            format_rate_bytes(ds.map(|x| x.write_bps).unwrap_or(0.0))
                        );
                        ui.label(
                            RichText::new(format!(
                                "{}  —  {:.0}%  {}",
                                d.display_title(),
                                ds.map(|x| x.active_pct).unwrap_or(0.0),
                                // In a narrow card the line breaks before the rates, not within them.
                                rates.replace(' ', "\u{a0}")
                            ))
                            .size(11.5),
                        );
                    }
                }
                nav = Some(ActiveTab::Disk(0));
            }
            OverviewCardKind::NetworkTraffic => {
                ui.label(RichText::new("Network").size(12.0).strong().color(palette.net_recv));
                if let Some(s) = &app.latest {
                    let recv: f64 = s.network.iter().map(|n| n.recv_bps).sum();
                    let send: f64 = s.network.iter().map(|n| n.send_bps).sum();
                    ui.label(RichText::new(format!("↓ {}", format_net_rate(recv, app.config.telemetry.net_unit))).size(17.0).strong());
                    ui.label(RichText::new(format!("↑ {}", format_net_rate(send, app.config.telemetry.net_unit))).size(12.5).color(palette.net_send));
                }
                nav = Some(ActiveTab::Network(0));
            }
            OverviewCardKind::MultiMetricTimeline => {
                ui.label(RichText::new("Multi-Metric Timeline (CPU / RAM / GPU)").size(12.0).strong().color(palette.accent));
                let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 92.0), Sense::hover());
                draw_sparkline(ui.painter(), r, &cpu_vals, 100.0, palette.cpu, palette.bg_elevated, palette.border, 0.16);
                let overlay = ui.painter();
                for (vals, col) in [(&mem_vals, palette.memory), (&gpu_vals, palette.gpu)] {
                    if vals.len() >= 2 {
                        let pts: Vec<Pos2> = vals
                            .iter()
                            .enumerate()
                            .map(|(i, &v)| {
                                Pos2::new(
                                    r.left() + (i as f32 / (vals.len() - 1) as f32) * r.width(),
                                    r.bottom() - (v / 100.0).clamp(0.0, 1.0) as f32 * r.height(),
                                )
                            })
                            .collect();
                        overlay.add(egui::Shape::line(pts, egui::Stroke::new(1.2_f32, col)));
                    }
                }
                nav = Some(ActiveTab::HistoryCompare);
            }
            OverviewCardKind::TopProcesses => {
                ui.label(RichText::new("Top Processes").size(12.0).strong().color(palette.accent));
                ui.add_space(4.0);
                if let Some(s) = &app.latest {
                    for p in s.top_processes.iter().take(5) {
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(RichText::new(format_bytes(p.mem_bytes)).size(11.0).color(palette.text_secondary));
                                ui.label(RichText::new(format!("{:.1}%", p.cpu_pct)).size(11.5).color(palette.cpu));
                                // The name comes last, so that it is cut where the numbers begin.
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.add(egui::Label::new(RichText::new(&p.name).size(11.5)).truncate());
                                });
                            });
                        });
                    }
                }
                nav = Some(ActiveTab::Processes);
            }
            OverviewCardKind::RecentSpikes => {
                ui.label(RichText::new("Recent Spikes").size(12.0).strong().color(palette.warn));
                ui.add_space(4.0);
                if app.recent_spikes.is_empty() {
                    ui.label(RichText::new("All metrics nominal").size(11.5).color(palette.text_secondary));
                } else {
                    for sp in app.recent_spikes.iter().take(4) {
                        ui.label(RichText::new(format!("{} — {} {:.0}", format_time_hhmmss(sp.ts), sp.label, sp.value)).size(11.0));
                    }
                }
                nav = Some(ActiveTab::HistoryCompare);
            }
            OverviewCardKind::HardwareSummary => {
                ui.label(RichText::new("Hardware Inventory").size(12.0).strong());
                ui.label(RichText::new(format!("CPU: {} ({}C / {}T)", app.inventory.cpu.name, app.inventory.cpu.cores, app.inventory.cpu.logical_processors)).size(11.5));
                ui.label(RichText::new(format!("RAM: {} @ {} MT/s ({} of {} slots)", format_bytes(app.inventory.memory.total_bytes), app.inventory.memory.speed_mts, app.inventory.memory.slots_used, app.inventory.memory.slots_total)).size(11.5));
                if let Some(g) = app.inventory.gpus.first() {
                    ui.label(RichText::new(format!("GPU: {} ({})", g.name, format_bytes(g.vram_total_bytes))).size(11.5));
                }
                ui.label(RichText::new(format!("OS: {} {} (Build {})", app.inventory.os.caption, app.inventory.os.version, app.inventory.os.build)).size(11.5));
            }
        }
    });

    if !app.overview_edit_mode
        && ui
            .interact(resp.response.rect, ui.make_persistent_id(format!("ov_{:?}", kind)), Sense::click())
            .clicked()
    {
        nav
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppConfig, FontChoice};
    use crate::model::{CpuSample, DiskInventory, GpuSample, ProcessSample, SpikeEvent, SpikeSeverity, SystemStateSample, TelemetrySample};
    use crate::ui::theme::load_windows_fonts;
    use egui::{Rect, Shape};

    fn texts(shape: &Shape, found: &mut Vec<(String, Rect)>) {
        match shape {
            Shape::Text(t) => found.push((t.galley.text().to_owned(), t.visual_bounding_rect())),
            Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, found)),
            _ => {}
        }
    }

    #[test]
    fn everything_fits_and_no_texts_overlap() {
        let mut app = DashboardApp::new(crate::ipc::PipeClient::unconnected(), Default::default(), Some("overview".into()), None);
        for card in &mut app.config.dashboard.overview_cards {
            card.enabled = true;
        }
        let process = |name: &str| ProcessSample { name: name.into(), cpu_pct: 12.5, mem_bytes: 3 << 30, ..Default::default() };
        app.latest = Some(TelemetrySample {
            cpu: CpuSample { cores_pct: vec![100.0; 24], total_pct: 100.0, speed_ghz: 5.25, ..Default::default() },
            gpus: vec![GpuSample { util_pct: 100.0, temp_c: Some(88.0), power_w: Some(575.0), ..Default::default() }],
            top_processes: vec![process("short.exe"), process(&"a very long process name ".repeat(20))],
            ..Default::default()
        });
        app.inventory.disks = vec![DiskInventory { drive_letters: vec!["C:".into(), "D:".into()], ..Default::default() }; 2];
        let spike = SpikeEvent {
            id: 1,
            ts: 1_700_000_000,
            subsystem: "cpu".into(),
            metric: "cpu".into(),
            label: "CPU Utilization".into(),
            value: 97.0,
            threshold: 85.0,
            severity: SpikeSeverity::Critical,
            top_process: String::new(),
            top_pid: 0,
        };
        app.recent_spikes = vec![spike; 4];
        let palette = ResolvedPalette::from_config(&AppConfig::default(), &SystemStateSample::default(), true);

        // The page in a window of 960, 1320 and 2560 points, and of 960 pixels at the largest scale.
        for width in [682.0, 1042.0, 2282.0, 490.0] {
            let ctx = egui::Context::default();
            load_windows_fonts(&ctx, FontChoice::SegoeUI);
            let page = Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 3000.0));
            let input = egui::RawInput { screen_rect: Some(page), ..Default::default() };
            let output = ctx.run(input, |ctx| {
                egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| {
                    draw(&mut app, ui, &palette);
                    assert!(ui.min_rect().right() <= width + 0.5, "{} is wider than {width}", ui.min_rect());
                });
            });
            let mut found = Vec::new();
            output.shapes.iter().for_each(|s| texts(&s.shape, &mut found));
            assert!(found.len() > 40, "only {} texts", found.len());
            for (i, (a, a_rect)) in found.iter().enumerate() {
                assert!(a_rect.right() <= width, "{a:?} leaves the page at {width}");
                for (b, b_rect) in &found[i + 1..] {
                    assert!(!a_rect.shrink(0.5).intersects(b_rect.shrink(0.5)), "{a:?} overlaps {b:?} at {width}");
                }
            }
        }
    }
}
