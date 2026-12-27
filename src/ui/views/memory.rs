use crate::format::{format_bytes, format_bytes_gb};
use crate::ui::charts::{draw_perf_chart, ChartOptions, ChartSeries};
use crate::ui::dashboard::DashboardApp;
use crate::ui::theme::{with_alpha, ResolvedPalette};
use crate::ui::views::cpu::{spec_row, stat_big};
use egui::{Color32, Rect, RichText, Sense, Vec2};

pub fn draw(app: &mut DashboardApp, ui: &mut egui::Ui, palette: &ResolvedPalette) {
    let total_gb = app.inventory.memory.total_bytes as f64 / 1073741824.0;
    ui.horizontal(|ui| {
        ui.label(RichText::new("Memory").size(26.0).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::BOTTOM), |ui| {
            ui.label(RichText::new(format!("{:.1} GB", total_gb)).size(17.0));
        });
    });

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.checkbox(&mut app.mem_show_commit, "Show committed overlay");
        ui.checkbox(&mut app.mem_show_cached, "Show cached overlay");
    });
    ui.add_space(4.0);

    let pts = app.active_points();
    let timestamps: Vec<u64> = pts.iter().map(|p| p.ts).collect();
    let mem_vals: Vec<f64> = pts.iter().map(|p| p.mem_pct as f64).collect();
    let min_env: Vec<f64> = pts.iter().map(|p| p.mem_min as f64).collect();
    let max_env: Vec<f64> = pts.iter().map(|p| p.mem_max as f64).collect();
    let total_bytes = app.inventory.memory.total_bytes.max(1) as f64;
    let commit_vals: Vec<f64> = pts
        .iter()
        .map(|p| ((p.mem_commit_bytes as f64 / total_bytes) * 100.0).min(100.0))
        .collect();
    let cached_vals: Vec<f64> = pts
        .iter()
        .map(|p| ((p.mem_cached_bytes as f64 / total_bytes) * 100.0).min(100.0))
        .collect();

    let mut series = vec![ChartSeries {
        label: "In Use",
        values: &mem_vals,
        min_env: if app.queried.tier != "raw" { Some(&min_env) } else { None },
        max_env: if app.queried.tier != "raw" { Some(&max_env) } else { None },
        color: palette.memory,
        dashed: false,
        fill: true,
        unit: "%",
    }];
    if app.mem_show_commit {
        series.push(ChartSeries {
            label: "Committed",
            values: &commit_vals,
            min_env: None,
            max_env: None,
            color: palette.accent,
            dashed: true,
            fill: false,
            unit: "%",
        });
    }
    if app.mem_show_cached {
        series.push(ChartSeries {
            label: "Cached",
            values: &cached_vals,
            min_env: None,
            max_env: None,
            color: palette.disk,
            dashed: true,
            fill: false,
            unit: "%",
        });
    }

    let opts = ChartOptions {
        height: 260.0,
        y_label_top: Some(format!("{:.1} GB", total_gb)),
        y_label_bottom: Some("0".into()),
        timestamps: &timestamps,
        range: app.range,
        warn_line: Some(app.config.alerts.mem_pct.warning as f64),
        crit_line: Some(app.config.alerts.mem_pct.critical as f64),
        ..Default::default()
    };
    let out = draw_perf_chart(ui, palette, &app.config.charts, &series, &opts, Some(&mut app.sync_hover_idx), "mem_main");
    if let Some((f, t)) = out.zoom_range {
        app.zoom_to(f, t);
    }
    if out.reset_zoom {
        app.reset_zoom();
    }

    ui.add_space(12.0);

    // Interactive Memory Composition Bar
    if let Some(s) = &app.latest {
        ui.label(RichText::new("Memory composition").size(11.5).color(palette.text_secondary));
        ui.add_space(4.0);
        let avail_w = ui.available_width();
        let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, 32.0), Sense::hover());
        ui.painter().rect_filled(bar_rect, 4.0, palette.bg_elevated);

        let tot = s.memory.total_bytes.max(1) as f64;
        let used = s.memory.used_bytes as f64;
        let cached = s.memory.cached_bytes.min(s.memory.available_bytes) as f64;
        let hw = s.memory.hardware_reserved_bytes as f64;
        let free = (tot - used - cached).max(0.0);

        let segs = [
            ("In use", used, palette.memory),
            ("Standby / Cached", cached, with_alpha(palette.memory, 0.35)),
            ("Free", free, Color32::TRANSPARENT),
        ];
        let mut x = bar_rect.left();
        for (lbl, bytes, col) in segs {
            let sw = ((bytes / tot) as f32 * bar_rect.width()).max(0.0);
            if sw > 0.5 && col != Color32::TRANSPARENT {
                let r = Rect::from_min_size(egui::Pos2::new(x, bar_rect.top()), Vec2::new(sw, bar_rect.height()));
                ui.painter().rect_filled(r, 0.0, col);
                let resp = ui.interact(r, ui.make_persistent_id(format!("mem_seg_{}", lbl)), Sense::hover());
                resp.on_hover_text(format!("{}: {}", lbl, format_bytes(bytes as u64)));
            }
            x += sw;
        }
        ui.painter().rect_stroke(bar_rect, 4.0, egui::Stroke::new(1.0_f32, palette.border));
        let _ = hw;

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            legend_dot(ui, palette.memory, &format!("In use ({})", format_bytes(s.memory.used_bytes)));
            legend_dot(ui, with_alpha(palette.memory, 0.35), &format!("Cached ({})", format_bytes(s.memory.cached_bytes)));
            legend_dot(ui, palette.bg_elevated, &format!("Free ({})", format_bytes(free as u64)));
        });

        ui.add_space(16.0);

        ui.columns(2, |cols| {
            let left = &mut cols[0];
            left.horizontal(|ui| {
                stat_big(ui, palette, "In use", &format!("{} GB", format_bytes_gb(s.memory.used_bytes)));
                ui.add_space(24.0);
                stat_big(ui, palette, "Available", &format!("{} GB", format_bytes_gb(s.memory.available_bytes)));
            });
            left.add_space(10.0);
            left.horizontal(|ui| {
                stat_big(
                    ui,
                    palette,
                    "Committed",
                    &format!(
                        "{}/{} GB",
                        format_bytes_gb(s.memory.commit_used_bytes),
                        format_bytes_gb(s.memory.commit_limit_bytes)
                    ),
                );
                ui.add_space(24.0);
                stat_big(ui, palette, "Cached", &format!("{} GB", format_bytes_gb(s.memory.cached_bytes)));
            });
            left.add_space(10.0);
            left.horizontal(|ui| {
                stat_big(ui, palette, "Paged pool", &format_bytes(s.memory.paged_pool_bytes));
                ui.add_space(24.0);
                stat_big(ui, palette, "Non-paged pool", &format_bytes(s.memory.non_paged_pool_bytes));
            });

            let right = &mut cols[1];
            egui::Grid::new("mem_specs_grid").num_columns(2).spacing([24.0, 5.0]).show(right, |ui| {
                spec_row(
                    ui,
                    palette,
                    "Speed:",
                    &if app.inventory.memory.speed_mts > 0 {
                        format!("{} MT/s", app.inventory.memory.speed_mts)
                    } else {
                        "Unknown".into()
                    },
                );
                spec_row(
                    ui,
                    palette,
                    "Slots used:",
                    &if app.inventory.memory.slots_total > 0 {
                        format!("{} of {}", app.inventory.memory.slots_used, app.inventory.memory.slots_total)
                    } else {
                        "Unknown".into()
                    },
                );
                spec_row(ui, palette, "Form factor:", &app.inventory.memory.form_factor);
                spec_row(ui, palette, "Hardware reserved:", &format_bytes(s.memory.hardware_reserved_bytes));
            });

            if !app.inventory.memory.modules.is_empty() {
                right.add_space(10.0);
                right.label(RichText::new("Installed DIMMs").size(11.5).color(palette.text_secondary));
                for m in &app.inventory.memory.modules {
                    let volt = if m.voltage_mv > 0 {
                        format!(" · {:.2} V", m.voltage_mv as f32 / 1000.0)
                    } else {
                        String::new()
                    };
                    let extra = if !m.part_number.is_empty() {
                        &m.part_number
                    } else {
                        &m.manufacturer
                    };
                    right.label(
                        RichText::new(format!(
                            "• {} — {} {} @ {} MT/s{} {}",
                            if m.locator.is_empty() { "Slot" } else { &m.locator },
                            format_bytes(m.capacity_bytes),
                            if m.memory_type.is_empty() { "DRAM" } else { &m.memory_type },
                            m.speed_mts,
                            volt,
                            extra
                        ))
                        .size(11.5),
                    );
                }
            }
        });
    }
}

fn legend_dot(ui: &mut egui::Ui, c: Color32, text: &str) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
        ui.painter().rect_filled(r, 2.0, c);
        ui.label(RichText::new(text).size(11.0));
    });
}
