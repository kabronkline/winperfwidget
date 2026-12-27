use crate::format::format_time_hhmmss;
use crate::model::SpikeSeverity;
use crate::ui::charts::{draw_perf_chart, ChartOptions, ChartSeries};
use crate::ui::dashboard::DashboardApp;
use crate::ui::theme::{card_frame, with_alpha, ResolvedPalette};
use egui::{RichText, Sense, Vec2};

pub fn draw(app: &mut DashboardApp, ui: &mut egui::Ui, palette: &ResolvedPalette) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("History & Compare").size(26.0).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .button(RichText::new("Clear History").size(11.5).color(palette.crit))
                .clicked()
            {
                app.clear_history();
            }
            ui.checkbox(&mut app.compare_normalized, "Normalize (0–100%)");
        });
    });

    ui.add_space(6.0);
    let metric_meta: [(&str, egui::Color32); 8] = [
        ("CPU %", palette.cpu),
        ("RAM %", palette.memory),
        ("GPU %", palette.gpu),
        ("GPU Temp °C", palette.gpu_temp),
        ("GPU Power W", palette.warn),
        ("Disk 0 %", palette.disk),
        ("Net Recv Mbps", palette.net_recv),
        ("Net Send Mbps", palette.net_send),
    ];

    ui.horizontal_wrapped(|ui| {
        for (i, (label, col)) in metric_meta.iter().enumerate() {
            let active = app.compare_enabled[i];
            let btn = egui::Button::new(
                RichText::new(*label)
                    .size(11.5)
                    .color(if active { *col } else { palette.text_secondary }),
            )
            .fill(if active { with_alpha(*col, 0.16) } else { palette.bg_elevated })
            .stroke(egui::Stroke::new(1.0_f32, if active { *col } else { palette.border }));
            if ui.add(btn).clicked() {
                app.compare_enabled[i] = !app.compare_enabled[i];
            }
        }
    });

    ui.add_space(8.0);
    let pts = app.active_points().to_vec();
    let timestamps: Vec<u64> = pts.iter().map(|p| p.ts).collect();

    let cpu_v: Vec<f64> = pts.iter().map(|p| p.cpu_pct as f64).collect();
    let mem_v: Vec<f64> = pts.iter().map(|p| p.mem_pct as f64).collect();
    let gpu_v: Vec<f64> = pts.iter().map(|p| p.gpu_pct as f64).collect();
    let temp_v: Vec<f64> = pts.iter().map(|p| p.gpu_temp_c.unwrap_or(0.0) as f64).collect();
    let pwr_raw: Vec<f64> = pts.iter().map(|p| p.gpu_power_w.unwrap_or(0.0) as f64).collect();
    let pwr_max = app
        .latest
        .as_ref()
        .and_then(|s| s.gpus.first())
        .and_then(|g| g.power_limit_w)
        .unwrap_or(360.0) as f64;
    let pwr_v: Vec<f64> = if app.compare_normalized {
        pwr_raw.iter().map(|v| (v / pwr_max.max(1.0)) * 100.0).collect()
    } else {
        pwr_raw
    };
    let disk_v: Vec<f64> = pts.iter().map(|p| p.disk_active(0) as f64).collect();
    let recv_raw: Vec<f64> = pts.iter().map(|p| p.net_recv_bps * 8.0 / 1_000_000.0).collect();
    let send_raw: Vec<f64> = pts.iter().map(|p| p.net_send_bps * 8.0 / 1_000_000.0).collect();
    let net_peak = recv_raw
        .iter()
        .chain(send_raw.iter())
        .copied()
        .fold(1.0f64, f64::max);
    let recv_v: Vec<f64> = if app.compare_normalized {
        recv_raw.iter().map(|v| (v / net_peak) * 100.0).collect()
    } else {
        recv_raw
    };
    let send_v: Vec<f64> = if app.compare_normalized {
        send_raw.iter().map(|v| (v / net_peak) * 100.0).collect()
    } else {
        send_raw
    };

    let all_vecs: [&[f64]; 8] = [&cpu_v, &mem_v, &gpu_v, &temp_v, &pwr_v, &disk_v, &recv_v, &send_v];
    let units = ["%", "%", "%", "°C", if app.compare_normalized { "% TDP" } else { " W" }, "%", if app.compare_normalized { "% peak" } else { " Mbps" }, if app.compare_normalized { "% peak" } else { " Mbps" }];

    let mut series = Vec::new();
    for i in 0..8 {
        if app.compare_enabled[i] {
            series.push(ChartSeries {
                label: metric_meta[i].0,
                values: all_vecs[i],
                min_env: None,
                max_env: None,
                color: metric_meta[i].1,
                dashed: false,
                fill: series.is_empty(),
                unit: units[i],
            });
        }
    }

    let opts = ChartOptions {
        height: 310.0,
        y_min: 0.0,
        y_max: 100.0,
        auto_scale: !app.compare_normalized,
        y_label_top: Some(if app.compare_normalized { "100% (norm)".into() } else { "Auto".into() }),
        y_label_bottom: Some("0".into()),
        timestamps: &timestamps,
        range: app.range,
        spikes: if app.config.alerts.show_spike_markers { &app.queried.spikes } else { &[] },
        ..Default::default()
    };

    let out = draw_perf_chart(ui, palette, &app.config.charts, &series, &opts, Some(&mut app.sync_hover_idx), "hist_compare");
    if let Some((f, t)) = out.zoom_range {
        app.zoom_to(f, t);
    }
    if out.reset_zoom {
        app.reset_zoom();
    }

    ui.label(
        RichText::new("Tip: Drag across the chart to zoom into any time window. Double-click to reset zoom.")
            .size(10.5)
            .color(palette.text_secondary),
    );

    ui.add_space(14.0);

    // Detected Spikes & Threshold Alerts panel
    card_frame(palette).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Detected Spikes & Alerts").size(14.0).strong());
            ui.label(
                RichText::new(format!("({} in window)", app.queried.spikes.len()))
                    .size(11.5)
                    .color(palette.text_secondary),
            );
        });
        ui.add_space(6.0);
        if app.queried.spikes.is_empty() {
            ui.label(
                RichText::new("No threshold breaches recorded in the selected window.")
                    .size(12.0)
                    .color(palette.text_secondary),
            );
        } else {
            let mut jump_ts: Option<u64> = None;
            for sp in app.queried.spikes.iter().rev().take(20) {
                let col = if sp.severity == SpikeSeverity::Critical { palette.crit } else { palette.warn };
                let row = ui.horizontal(|ui| {
                    let (d, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                    ui.painter().circle_filled(d.center(), 3.5, col);
                    ui.label(RichText::new(format_time_hhmmss(sp.ts)).size(11.5).monospace());
                    ui.label(RichText::new(&sp.label).size(11.5).strong());
                    ui.label(RichText::new(format!("{:.1} (>{:.0})", sp.value, sp.threshold)).size(11.5).color(col));
                    ui.label(RichText::new(format!("Top: {}", sp.top_process)).size(11.0).color(palette.text_secondary));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Zoom ±2m").clicked() {
                            jump_ts = Some(sp.ts);
                        }
                    });
                });
                let _ = row;
            }
            if let Some(ts) = jump_ts {
                app.zoom_to(ts.saturating_sub(120_000), ts + 120_000);
            }
        }
    });
}
