use crate::config::CpuViewMode;
use crate::format::{format_cache_kb, format_uptime};
use crate::ui::charts::{draw_perf_chart, ChartOptions, ChartSeries};
use crate::ui::dashboard::DashboardApp;
use crate::ui::theme::{with_alpha, ResolvedPalette};
use egui::{Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Vec2};

pub fn draw(app: &mut DashboardApp, ui: &mut egui::Ui, palette: &ResolvedPalette) {
    // Header matching ref.png: big "CPU" on left, full CPU model on right
    ui.horizontal(|ui| {
        ui.label(RichText::new("CPU").size(26.0).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::BOTTOM), |ui| {
            ui.label(RichText::new(&app.inventory.cpu.name).size(17.0));
        });
    });

    ui.add_space(6.0);

    // View mode controls
    ui.horizontal_wrapped(|ui| {
        for (mode, label) in [
            (CpuViewMode::LogicalGrid, "Logical processors"),
            (CpuViewMode::Overall, "Overall utilization"),
            (CpuViewMode::Bars, "Core bars"),
            (CpuViewMode::Heatmap, "Heatmap"),
        ] {
            let sel = app.cpu_view_mode == mode;
            if ui
                .selectable_label(sel, RichText::new(label).size(12.0))
                .clicked()
            {
                app.cpu_view_mode = mode;
                app.cpu_focused_core = None;
            }
        }

        ui.separator();
        ui.checkbox(&mut app.cpu_show_kernel, RichText::new("Kernel times").size(12.0));

        if app.cpu_view_mode == CpuViewMode::LogicalGrid {
            ui.separator();
            ui.label(RichText::new("Cols:").size(11.5).color(palette.text_secondary));
            for (c, lbl) in [(0u32, "Auto"), (4, "4"), (6, "6"), (8, "8")] {
                if ui.selectable_label(app.cpu_grid_cols == c, lbl).clicked() {
                    app.cpu_grid_cols = c;
                }
            }
        }

        if let Some(fc) = app.cpu_focused_core {
            ui.separator();
            if ui
                .button(RichText::new(format!("← Back to all cores (Core {})", fc)).size(11.5).color(palette.accent))
                .clicked()
            {
                app.cpu_focused_core = None;
            }
        }
    });

    ui.add_space(6.0);

    let pts = app.active_points().to_vec();
    let timestamps: Vec<u64> = pts.iter().map(|p| p.ts).collect();
    let cpu_spikes: Vec<_> = app
        .queried
        .spikes
        .iter()
        .filter(|s| s.subsystem == "CPU")
        .cloned()
        .collect();

    // Subtitle like ref.png
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("% Utilization over {}", app.range.label()))
                .size(11.5)
                .color(palette.text_secondary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new("100%").size(11.0).color(palette.text_secondary));
        });
    });

    ui.add_space(2.0);

    // Focused single core view
    if let Some(core_idx) = app.cpu_focused_core {
        let vals: Vec<f64> = pts
            .iter()
            .map(|p| p.cores_pct.get(core_idx).copied().unwrap_or(0.0) as f64)
            .collect();
        let series = [ChartSeries {
            label: "Logical Processor",
            values: &vals,
            min_env: None,
            max_env: None,
            color: palette.cpu,
            dashed: false,
            fill: true,
            unit: "%",
        }];
        let opts = ChartOptions {
            height: 320.0,
            y_label_top: Some(format!("Logical Processor #{} — 100%", core_idx)),
            y_label_bottom: Some("0".into()),
            timestamps: &timestamps,
            range: app.range,
            warn_line: Some(app.config.alerts.cpu_pct.warning as f64),
            crit_line: Some(app.config.alerts.cpu_pct.critical as f64),
            spikes: &cpu_spikes,
            ..Default::default()
        };
        let out = draw_perf_chart(
            ui,
            palette,
            &app.config.charts,
            &series,
            &opts,
            Some(&mut app.sync_hover_idx),
            &format!("cpu_focus_{}", core_idx),
        );
        if let Some((f, t)) = out.zoom_range {
            app.zoom_to(f, t);
        }
        if out.reset_zoom {
            app.reset_zoom();
        }
    } else {
        match app.cpu_view_mode {
            CpuViewMode::LogicalGrid => {
                let n_cores = app
                    .latest
                    .as_ref()
                    .map(|s| s.cpu.cores_pct.len())
                    .filter(|&n| n > 0)
                    .unwrap_or(app.inventory.cpu.logical_processors.max(1) as usize);

                // Exact 6x4 layout for 24-core Ryzen 9 9900X3D just like ref.png!
                let cols = if app.cpu_grid_cols > 0 {
                    app.cpu_grid_cols as usize
                } else if n_cores >= 24 {
                    6
                } else if n_cores >= 16 {
                    4
                } else if n_cores >= 12 {
                    4
                } else if n_cores >= 8 {
                    4
                } else if n_cores >= 4 {
                    2
                } else {
                    1
                };
                let rows = (n_cores + cols - 1) / cols;
                let avail_w = ui.available_width();
                let gap = 6.0;
                let cell_w = ((avail_w - gap * (cols as f32 - 1.0)) / cols as f32).max(60.0);
                let cell_h = (420.0 / rows as f32).clamp(68.0, 125.0);

                for r in 0..rows {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for c in 0..cols {
                            let idx = r * cols + c;
                            if idx >= n_cores {
                                continue;
                            }
                            let vals: Vec<f64> = pts
                                .iter()
                                .map(|p| p.cores_pct.get(idx).copied().unwrap_or(0.0) as f64)
                                .collect();
                            let cur_v = vals.last().copied().unwrap_or(0.0);
                            let cur_mhz = app
                                .latest
                                .as_ref()
                                .and_then(|s| s.cpu.cores_mhz.get(idx))
                                .copied();
                            let parked = app
                                .latest
                                .as_ref()
                                .and_then(|s| s.cpu.cores_parked.get(idx))
                                .copied()
                                .unwrap_or(false);
                            let badge = if let Some(mhz) = cur_mhz {
                                format!(
                                    "{}  {:.0}%  {:.1}G{}",
                                    idx,
                                    cur_v,
                                    mhz as f32 / 1000.0,
                                    if parked { " [P]" } else { "" }
                                )
                            } else {
                                format!("{}  {:.0}%", idx, cur_v)
                            };
                            let series = [ChartSeries {
                                label: "Core",
                                values: &vals,
                                min_env: None,
                                max_env: None,
                                color: palette.cpu,
                                dashed: false,
                                fill: true,
                                unit: "%",
                            }];
                            let opts = ChartOptions {
                                height: cell_h,
                                compact: true,
                                show_axes: false,
                                border_color: Some(with_alpha(palette.cpu, 0.5)),
                                corner_badge: Some(badge),
                                ..Default::default()
                            };
                            ui.allocate_ui(Vec2::new(cell_w, cell_h), |ui| {
                                let out = draw_perf_chart(
                                    ui,
                                    palette,
                                    &app.config.charts,
                                    &series,
                                    &opts,
                                    Some(&mut app.sync_hover_idx),
                                    &format!("core_{}", idx),
                                );
                                if out.clicked {
                                    app.cpu_focused_core = Some(idx);
                                }
                            });
                        }
                    });
                    ui.add_space(gap);
                }
            }
            CpuViewMode::Overall => {
                let total_vals: Vec<f64> = pts.iter().map(|p| p.cpu_pct as f64).collect();
                let min_env: Vec<f64> = pts.iter().map(|p| p.cpu_min as f64).collect();
                let max_env: Vec<f64> = pts.iter().map(|p| p.cpu_max as f64).collect();
                let kernel_vals: Vec<f64> = pts.iter().map(|p| p.cpu_kernel_pct as f64).collect();
                let ghz_vals: Vec<f64> = pts.iter().map(|p| p.cpu_ghz as f64).collect();

                let mut series = vec![ChartSeries {
                    label: "Total CPU",
                    values: &total_vals,
                    min_env: if app.queried.tier != "raw" { Some(&min_env) } else { None },
                    max_env: if app.queried.tier != "raw" { Some(&max_env) } else { None },
                    color: palette.cpu,
                    dashed: false,
                    fill: true,
                    unit: "%",
                }];
                if app.cpu_show_kernel {
                    series.push(ChartSeries {
                        label: "Kernel",
                        values: &kernel_vals,
                        min_env: None,
                        max_env: None,
                        color: palette.cpu_kernel,
                        dashed: true,
                        fill: false,
                        unit: "%",
                    });
                }
                let opts = ChartOptions {
                    height: 290.0,
                    y_label_top: Some("100%".into()),
                    y_label_bottom: Some("0".into()),
                    timestamps: &timestamps,
                    range: app.range,
                    warn_line: Some(app.config.alerts.cpu_pct.warning as f64),
                    crit_line: Some(app.config.alerts.cpu_pct.critical as f64),
                    spikes: &cpu_spikes,
                    ..Default::default()
                };
                let out = draw_perf_chart(
                    ui,
                    palette,
                    &app.config.charts,
                    &series,
                    &opts,
                    Some(&mut app.sync_hover_idx),
                    "cpu_overall",
                );
                if let Some((f, t)) = out.zoom_range {
                    app.zoom_to(f, t);
                }
                if out.reset_zoom {
                    app.reset_zoom();
                }

                ui.add_space(10.0);
                ui.label(RichText::new("Clock Speed (GHz)").size(11.5).color(palette.text_secondary));
                let ghz_series = [ChartSeries {
                    label: "Clock",
                    values: &ghz_vals,
                    min_env: None,
                    max_env: None,
                    color: palette.accent,
                    dashed: false,
                    fill: true,
                    unit: " GHz",
                }];
                let max_ghz = ghz_vals.iter().copied().fold(app.inventory.cpu.base_speed_ghz as f64, f64::max).max(4.0) * 1.1;
                let ghz_opts = ChartOptions {
                    height: 110.0,
                    y_min: 0.0,
                    y_max: max_ghz,
                    y_label_top: Some(format!("{:.1} GHz", max_ghz)),
                    timestamps: &timestamps,
                    range: app.range,
                    ..Default::default()
                };
                let _ = draw_perf_chart(
                    ui,
                    palette,
                    &app.config.charts,
                    &ghz_series,
                    &ghz_opts,
                    Some(&mut app.sync_hover_idx),
                    "cpu_ghz",
                );
            }
            CpuViewMode::Bars => {
                if let Some(s) = &app.latest {
                    let n = s.cpu.cores_pct.len().max(1);
                    let cols = if n >= 16 { 2 } else { 1 };
                    let per_col = (n + cols - 1) / cols;
                    ui.columns(cols, |ui_cols| {
                        for (ci, col_ui) in ui_cols.iter_mut().enumerate() {
                            for i in (ci * per_col)..((ci + 1) * per_col).min(n) {
                                let v = s.cpu.cores_pct[i];
                                col_ui.horizontal(|ui| {
                                    ui.label(RichText::new(format!("Core {:02}", i)).size(11.0).monospace());
                                    let (r, _) = ui.allocate_exact_size(Vec2::new((ui.available_width() - 48.0).max(80.0), 16.0), Sense::hover());
                                    ui.painter().rect_filled(r, 3.0, palette.bg_elevated);
                                    let fw = r.width() * (v / 100.0).clamp(0.0, 1.0);
                                    let bar_c = if v >= 85.0 { palette.crit } else if v >= 60.0 { palette.warn } else { palette.cpu };
                                    ui.painter().rect_filled(Rect::from_min_size(r.min, Vec2::new(fw, r.height())), 3.0, bar_c);
                                    ui.label(RichText::new(format!("{:3.0}%", v)).size(11.0).monospace());
                                });
                                col_ui.add_space(3.0);
                            }
                        }
                    });
                }
            }
            CpuViewMode::Heatmap => {
                if let Some(s) = &app.latest {
                    let n = s.cpu.cores_pct.len().max(1);
                    let cols = if n >= 24 { 6 } else { 4 };
                    let rows = (n + cols - 1) / cols;
                    let gap = 6.0;
                    let cw = ((ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32).max(60.0);
                    let ch = 76.0;
                    for r in 0..rows {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for c in 0..cols {
                                let idx = r * cols + c;
                                if idx >= n {
                                    continue;
                                }
                                let v = s.cpu.cores_pct[idx];
                                let heat = (v / 100.0).clamp(0.0, 1.0);
                                let bg = lerp_color(
                                    with_alpha(palette.cpu, 0.14),
                                    if heat > 0.75 { palette.crit } else { palette.cpu },
                                    heat.powf(0.75),
                                );
                                let (rect, resp) = ui.allocate_exact_size(Vec2::new(cw, ch), Sense::click());
                                ui.painter().rect_filled(rect, 6.0, bg);
                                ui.painter().rect_stroke(rect, 6.0, egui::Stroke::new(1.0_f32, palette.border));
                                let text_c = if heat > 0.55 { Color32::WHITE } else { palette.text_primary };
                                ui.painter().text(
                                    Pos2::new(rect.left() + 8.0, rect.top() + 8.0),
                                    Align2::LEFT_TOP,
                                    format!("LP {}", idx),
                                    FontId::proportional(10.5),
                                    with_alpha(text_c, 0.85),
                                );
                                ui.painter().text(
                                    rect.center() + Vec2::new(0.0, 6.0),
                                    Align2::CENTER_CENTER,
                                    format!("{:.0}%", v),
                                    FontId::proportional(18.0),
                                    text_c,
                                );
                                if resp.clicked() {
                                    app.cpu_focused_core = Some(idx);
                                }
                            }
                        });
                        ui.add_space(gap);
                    }
                }
            }
        }
    }

    ui.add_space(16.0);

    // Exact two-column stats footer matching ref.png
    if let Some(s) = &app.latest {
        ui.columns(2, |cols| {
            let left = &mut cols[0];
            left.horizontal(|ui| {
                stat_big(ui, palette, "Utilization", &format!("{:.0}%", s.cpu.total_pct));
                ui.add_space(18.0);
                stat_big(ui, palette, "Speed", &format!("{:.2} GHz", s.cpu.speed_ghz));
                ui.add_space(18.0);
                stat_big(
                    ui,
                    palette,
                    "Power (RAPL)",
                    &s.cpu
                        .package_power_w
                        .map(|w| format!("{:.1} W", w))
                        .unwrap_or_else(|| "—".into()),
                );
                ui.add_space(18.0);
                stat_big(ui, palette, "Kernel", &format!("{:.1}%", s.cpu.kernel_pct));
            });
            left.add_space(10.0);
            left.horizontal(|ui| {
                stat_big(ui, palette, "Processes", &format!("{}", s.cpu.processes));
                ui.add_space(18.0);
                stat_big(ui, palette, "Threads", &format!("{}", s.cpu.threads));
                ui.add_space(18.0);
                stat_big(ui, palette, "Handles", &format!("{}", s.cpu.handles));
            });
            left.add_space(10.0);
            left.horizontal(|ui| {
                stat_big(ui, palette, "Up time", &format_uptime(s.cpu.uptime_sec));
                ui.add_space(24.0);
                stat_big(ui, palette, "Interrupts / DPC", &format!("{:.1}% / {:.1}%", s.cpu.interrupt_pct, s.cpu.dpc_pct));
            });

            let right = &mut cols[1];
            egui::Grid::new("cpu_specs_grid").num_columns(2).spacing([24.0, 4.0]).show(right, |ui| {
                spec_row(ui, palette, "Base speed:", &format!("{:.2} GHz", app.inventory.cpu.base_speed_ghz));
                spec_row(ui, palette, "Sockets:", &format!("{}", app.inventory.cpu.sockets));
                spec_row(ui, palette, "Cores:", &format!("{}", app.inventory.cpu.cores));
                spec_row(ui, palette, "Logical processors:", &format!("{}", app.inventory.cpu.logical_processors));
                spec_row(ui, palette, "Virtualization:", if app.inventory.cpu.virtualization { "Enabled" } else { "Disabled" });
                spec_row(ui, palette, "L1 cache:", &format_cache_kb(app.inventory.cpu.l1_cache_kb));
                spec_row(ui, palette, "L2 cache:", &format_cache_kb(app.inventory.cpu.l2_cache_kb));
                spec_row(ui, palette, "L3 cache:", &format_cache_kb(app.inventory.cpu.l3_cache_kb));
            });
        });
    }
}

pub fn stat_big(ui: &mut egui::Ui, palette: &ResolvedPalette, label: &str, value: &str) {
    ui.vertical(|ui| {
        ui.label(RichText::new(label).size(11.0).color(palette.text_secondary));
        ui.label(RichText::new(value).size(20.0).color(palette.text_primary));
    });
}

pub fn spec_row(ui: &mut egui::Ui, palette: &ResolvedPalette, k: &str, v: &str) {
    ui.label(RichText::new(k).size(12.0).color(palette.text_secondary));
    ui.label(RichText::new(v).size(12.0).strong().color(palette.text_primary));
    ui.end_row();
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgba_unmultiplied(
        (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t) as u8,
        (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t) as u8,
        (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t) as u8,
        (a.a() as f32 + (b.a() as f32 - a.a() as f32) * t) as u8,
    )
}
