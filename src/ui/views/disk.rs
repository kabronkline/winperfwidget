use crate::format::{format_bytes, format_rate_bytes};
use crate::ui::charts::{draw_perf_chart, ChartOptions, ChartSeries};
use crate::ui::dashboard::DashboardApp;
use crate::ui::theme::{with_alpha, ResolvedPalette};
use crate::ui::views::cpu::{spec_row, stat_big};
use egui::{Rect, RichText, Sense, Vec2};

pub fn draw(app: &mut DashboardApp, ui: &mut egui::Ui, palette: &ResolvedPalette, disk_idx: u32) {
    let Some(d_inv) = app.inventory.disks.iter().find(|d| d.index == disk_idx).cloned() else {
        ui.label("Disk not found.");
        return;
    };

    ui.horizontal(|ui| {
        ui.label(RichText::new(d_inv.display_title()).size(26.0).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::BOTTOM), |ui| {
            ui.label(RichText::new(&d_inv.model).size(17.0));
        });
    });

    ui.add_space(6.0);
    let pts = app.active_points();
    let timestamps: Vec<u64> = pts.iter().map(|p| p.ts).collect();
    let act_vals: Vec<f64> = pts.iter().map(|p| p.disk_active(disk_idx) as f64).collect();
    let read_vals: Vec<f64> = pts.iter().map(|p| p.disk_read(disk_idx) / (1024.0 * 1024.0)).collect();
    let write_vals: Vec<f64> = pts.iter().map(|p| p.disk_write(disk_idx) / (1024.0 * 1024.0)).collect();
    let iops_vals: Vec<f64> = pts.iter().map(|p| p.disk_iops_for(disk_idx)).collect();
    let resp_vals: Vec<f64> = pts.iter().map(|p| p.disk_resp_for(disk_idx) as f64).collect();

    ui.label(RichText::new("Active time (%)").size(11.5).color(palette.text_secondary));
    let s1 = [ChartSeries {
        label: "Active",
        values: &act_vals,
        min_env: None,
        max_env: None,
        color: palette.disk,
        dashed: false,
        fill: true,
        unit: "%",
    }];
    let o1 = ChartOptions {
        height: 190.0,
        y_label_top: Some("100%".into()),
        y_label_bottom: Some("0".into()),
        timestamps: &timestamps,
        range: app.range,
        warn_line: Some(app.config.alerts.disk_pct.warning as f64),
        crit_line: Some(app.config.alerts.disk_pct.critical as f64),
        ..Default::default()
    };
    let out = draw_perf_chart(ui, palette, &app.config.charts, &s1, &o1, Some(&mut app.sync_hover_idx), &format!("disk_act_{}", disk_idx));
    if let Some((f, t)) = out.zoom_range {
        app.zoom_to(f, t);
    }

    ui.add_space(10.0);
    ui.label(RichText::new("Disk transfer rate (MB/s) — Read solid / Write dashed").size(11.5).color(palette.text_secondary));
    let s2 = [
        ChartSeries {
            label: "Read",
            values: &read_vals,
            min_env: None,
            max_env: None,
            color: palette.disk,
            dashed: false,
            fill: true,
            unit: " MB/s",
        },
        ChartSeries {
            label: "Write",
            values: &write_vals,
            min_env: None,
            max_env: None,
            color: palette.warn,
            dashed: true,
            fill: false,
            unit: " MB/s",
        },
    ];
    let o2 = ChartOptions {
        height: 130.0,
        auto_scale: true,
        y_label_top: Some("Auto MB/s".into()),
        timestamps: &timestamps,
        range: app.range,
        ..Default::default()
    };
    let _ = draw_perf_chart(ui, palette, &app.config.charts, &s2, &o2, Some(&mut app.sync_hover_idx), &format!("disk_rw_{}", disk_idx));

    ui.add_space(10.0);
    ui.columns(2, |cols| {
        cols[0].label(RichText::new("IOPS (Read + Write)").size(11.0).color(palette.text_secondary));
        let si = [ChartSeries {
            label: "IOPS",
            values: &iops_vals,
            min_env: None,
            max_env: None,
            color: palette.accent,
            dashed: false,
            fill: true,
            unit: "",
        }];
        let oi = ChartOptions {
            height: 95.0,
            auto_scale: true,
            timestamps: &timestamps,
            range: app.range,
            ..Default::default()
        };
        let _ = draw_perf_chart(&mut cols[0], palette, &app.config.charts, &si, &oi, Some(&mut app.sync_hover_idx), &format!("disk_iops_{}", disk_idx));

        cols[1].label(RichText::new("Avg response time (ms)").size(11.0).color(palette.text_secondary));
        let sr = [ChartSeries {
            label: "Latency",
            values: &resp_vals,
            min_env: None,
            max_env: None,
            color: palette.gpu_temp,
            dashed: false,
            fill: true,
            unit: " ms",
        }];
        let or_ = ChartOptions {
            height: 95.0,
            auto_scale: true,
            timestamps: &timestamps,
            range: app.range,
            ..Default::default()
        };
        let _ = draw_perf_chart(&mut cols[1], palette, &app.config.charts, &sr, &or_, Some(&mut app.sync_hover_idx), &format!("disk_lat_{}", disk_idx));
    });

    // Volume capacity bars
    if !d_inv.volumes.is_empty() {
        ui.add_space(12.0);
        for vol in &d_inv.volumes {
            let used = vol.total_bytes.saturating_sub(vol.free_bytes);
            let frac = if vol.total_bytes > 0 { (used as f64 / vol.total_bytes as f64) as f32 } else { 0.0 };
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{} {}", vol.letter, vol.label)).size(12.0).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!(
                            "{} free of {} ({:.0}% used)",
                            format_bytes(vol.free_bytes),
                            format_bytes(vol.total_bytes),
                            frac * 100.0
                        ))
                        .size(11.5)
                        .color(palette.text_secondary),
                    );
                });
            });
            let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 12.0), Sense::hover());
            ui.painter().rect_filled(r, 4.0, palette.bg_elevated);
            let col = if frac > 0.9 { palette.crit } else if frac > 0.78 { palette.warn } else { palette.disk };
            ui.painter().rect_filled(Rect::from_min_size(r.min, Vec2::new(r.width() * frac, r.height())), 4.0, col);
            ui.painter().rect_stroke(r, 4.0, egui::Stroke::new(1.0_f32, with_alpha(palette.border, 0.8)));
            ui.add_space(4.0);
        }
    }

    ui.add_space(12.0);
    if let Some(s) = app.latest.as_ref().and_then(|s| s.disks.iter().find(|d| d.index == disk_idx)) {
        ui.columns(2, |cols| {
            cols[0].horizontal(|ui| {
                stat_big(ui, palette, "Active time", &format!("{:.0}%", s.active_pct));
                ui.add_space(20.0);
                stat_big(ui, palette, "Avg response", &format!("{:.2} ms", s.avg_response_ms));
                ui.add_space(20.0);
                stat_big(ui, palette, "Queue length", &format!("{:.1}", s.queue_length));
            });
            cols[0].add_space(8.0);
            cols[0].horizontal(|ui| {
                stat_big(ui, palette, "Read speed", &format_rate_bytes(s.read_bps));
                ui.add_space(20.0);
                stat_big(ui, palette, "Write speed", &format_rate_bytes(s.write_bps));
            });

            egui::Grid::new("disk_spec_grid").num_columns(2).spacing([20.0, 4.0]).show(&mut cols[1], |ui| {
                spec_row(ui, palette, "Capacity:", &format_bytes(d_inv.size_bytes));
                spec_row(ui, palette, "Type:", &d_inv.media_type);
                spec_row(ui, palette, "Interface:", &d_inv.interface_type);
                spec_row(ui, palette, "Read / Write IOPS:", &format!("{:.0} / {:.0}", s.read_iops, s.write_iops));
            });
        });
    }
}
