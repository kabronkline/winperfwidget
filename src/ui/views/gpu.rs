use crate::format::{format_bytes, format_temp, format_temp_value};
use crate::ui::charts::{draw_perf_chart, ChartOptions, ChartSeries};
use crate::ui::dashboard::DashboardApp;
use crate::ui::theme::{card_frame, ResolvedPalette};
use crate::ui::views::cpu::{spec_row, stat_big};
use egui::RichText;

const ENGINE_LABELS: &[&str] = &[
    "3D",
    "Copy",
    "Video Decode",
    "Video Encode",
    "Compute",
    "Memory Controller",
    "Temperature",
    "Power Draw",
    "Fan Speed",
];

pub fn draw(app: &mut DashboardApp, ui: &mut egui::Ui, palette: &ResolvedPalette, gpu_idx: u32) {
    let Some(g_inv) = app.inventory.gpus.iter().find(|g| g.index == gpu_idx).cloned() else {
        ui.label("GPU not found.");
        return;
    };

    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("GPU {}", gpu_idx)).size(26.0).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::BOTTOM), |ui| {
            ui.label(RichText::new(&g_inv.name).size(17.0));
        });
    });

    ui.add_space(6.0);
    let pts = app.active_points().to_vec();
    let timestamps: Vec<u64> = pts.iter().map(|p| p.ts).collect();
    let temp_unit = app.config.telemetry.temp_unit;
    let temp_unit_str = match temp_unit {
        crate::config::TempUnit::Celsius => "°C",
        crate::config::TempUnit::Fahrenheit => "°F",
    };

    // 2x2 Switchable Engine Grid (just like Task Manager GPU view + selectable Temp/Power/Fan!)
    for row in 0..2 {
        ui.columns(2, |cols| {
            for col in 0..2 {
                let slot = row * 2 + col;
                let choice = app.gpu_engine_slots[slot];
                let c_ui = &mut cols[col];
                c_ui.horizontal(|ui| {
                    let mut picked = choice;
                    egui::ComboBox::from_id_salt(format!("gpu_eng_{}_{}", gpu_idx, slot))
                        .width(145.0)
                        .selected_text(ENGINE_LABELS.get(choice).copied().unwrap_or("3D"))
                        .show_ui(ui, |ui| {
                            for (i, lbl) in ENGINE_LABELS.iter().enumerate() {
                                if ui.selectable_label(choice == i, *lbl).clicked() {
                                    picked = i;
                                }
                            }
                        });
                    app.gpu_engine_slots[slot] = picked;
                });

                let (vals, y_max, unit, color, label) = match choice {
                    0 => (pts.iter().map(|p| p.gpu_d3d_pct as f64).collect::<Vec<_>>(), 100.0, "%", palette.gpu, "3D"),
                    1 => (pts.iter().map(|p| p.gpu_copy_pct as f64).collect::<Vec<_>>(), 100.0, "%", palette.gpu, "Copy"),
                    2 => (pts.iter().map(|p| p.gpu_vdec_pct as f64).collect::<Vec<_>>(), 100.0, "%", palette.gpu, "Video Decode"),
                    3 => (pts.iter().map(|p| p.gpu_venc_pct as f64).collect::<Vec<_>>(), 100.0, "%", palette.gpu, "Video Encode"),
                    4 => (pts.iter().map(|p| p.gpu_compute_pct as f64).collect::<Vec<_>>(), 100.0, "%", palette.accent, "Compute"),
                    5 => (pts.iter().map(|p| p.gpu_mem_ctrl_pct as f64).collect::<Vec<_>>(), 100.0, "%", palette.vram, "Mem Ctrl"),
                    6 => (
                        pts.iter()
                            .map(|p| p.gpu_temp_c.map(|t| format_temp_value(t, temp_unit) as f64).unwrap_or(0.0))
                            .collect::<Vec<_>>(),
                        if matches!(temp_unit, crate::config::TempUnit::Celsius) { 105.0 } else { 220.0 },
                        temp_unit_str,
                        palette.gpu_temp,
                        "Temp",
                    ),
                    7 => (
                        pts.iter().map(|p| p.gpu_power_w.unwrap_or(0.0) as f64).collect::<Vec<_>>(),
                        app.latest
                            .as_ref()
                            .and_then(|s| s.gpus.iter().find(|g| g.index == gpu_idx))
                            .and_then(|g| g.power_limit_w)
                            .unwrap_or(400.0) as f64,
                        " W",
                        palette.warn,
                        "Power",
                    ),
                    _ => (pts.iter().map(|p| p.gpu_fan_pct.unwrap_or(0.0) as f64).collect::<Vec<_>>(), 100.0, "%", palette.cpu, "Fan"),
                };
                let cur_v = vals.last().copied().unwrap_or(0.0);
                let s = [ChartSeries {
                    label,
                    values: &vals,
                    min_env: None,
                    max_env: None,
                    color,
                    dashed: false,
                    fill: true,
                    unit,
                }];
                let o = ChartOptions {
                    height: 112.0,
                    y_min: 0.0,
                    y_max,
                    timestamps: &timestamps,
                    range: app.range,
                    compact: true,
                    show_axes: false,
                    corner_badge: Some(format!("{:.0}{}", cur_v, unit)),
                    ..Default::default()
                };
                let _ = draw_perf_chart(c_ui, palette, &app.config.charts, &s, &o, Some(&mut app.sync_hover_idx), &format!("gpu_slot_{}", slot));
            }
        });
        ui.add_space(6.0);
    }

    // Dedicated VRAM + Thermal/Power charts side-by-side
    ui.columns(2, |cols| {
        let vram_total_gb = (g_inv.vram_total_bytes.max(1) as f64) / 1073741824.0;
        let vram_vals: Vec<f64> = pts.iter().map(|p| p.gpu_vram_bytes as f64 / 1073741824.0).collect();
        cols[0].label(RichText::new("Dedicated GPU memory (VRAM)").size(11.5).color(palette.text_secondary));
        let vs = [ChartSeries {
            label: "VRAM",
            values: &vram_vals,
            min_env: None,
            max_env: None,
            color: palette.vram,
            dashed: false,
            fill: true,
            unit: " GB",
        }];
        let vo = ChartOptions {
            height: 118.0,
            y_min: 0.0,
            y_max: vram_total_gb,
            y_label_top: Some(format!("{:.1} GB", vram_total_gb)),
            timestamps: &timestamps,
            range: app.range,
            ..Default::default()
        };
        let _ = draw_perf_chart(&mut cols[0], palette, &app.config.charts, &vs, &vo, Some(&mut app.sync_hover_idx), "gpu_vram");

        cols[1].label(RichText::new("Overall GPU utilization & Temperature").size(11.5).color(palette.text_secondary));
        let util_vals: Vec<f64> = pts.iter().map(|p| p.gpu_pct as f64).collect();
        let temp_vals: Vec<f64> = pts.iter().map(|p| p.gpu_temp_c.unwrap_or(0.0) as f64).collect();
        let ts = [
            ChartSeries {
                label: "GPU Util",
                values: &util_vals,
                min_env: None,
                max_env: None,
                color: palette.gpu,
                dashed: false,
                fill: true,
                unit: "%",
            },
            ChartSeries {
                label: "Temp (°C)",
                values: &temp_vals,
                min_env: None,
                max_env: None,
                color: palette.gpu_temp,
                dashed: true,
                fill: false,
                unit: "°C",
            },
        ];
        let to = ChartOptions {
            height: 118.0,
            y_min: 0.0,
            y_max: 100.0,
            y_label_top: Some("100% / 100°C".into()),
            timestamps: &timestamps,
            range: app.range,
            warn_line: Some(app.config.alerts.gpu_temp_c.warning as f64),
            crit_line: Some(app.config.alerts.gpu_temp_c.critical as f64),
            ..Default::default()
        };
        let _ = draw_perf_chart(&mut cols[1], palette, &app.config.charts, &ts, &to, Some(&mut app.sync_hover_idx), "gpu_tp");
    });

    ui.add_space(14.0);
    if let Some(gs) = app.latest.as_ref().and_then(|s| s.gpus.iter().find(|g| g.index == gpu_idx)) {
        ui.columns(2, |cols| {
            cols[0].horizontal(|ui| {
                stat_big(ui, palette, "Utilization", &format!("{:.0}%", gs.util_pct));
                ui.add_space(20.0);
                stat_big(
                    ui,
                    palette,
                    "Temperature",
                    &gs.temp_c.map(|t| format_temp(t, temp_unit)).unwrap_or_else(|| "—".into()),
                );
                ui.add_space(20.0);
                stat_big(
                    ui,
                    palette,
                    "Power draw",
                    &match (gs.power_w, gs.power_limit_w) {
                        (Some(w), Some(l)) => format!("{:.1} / {:.0} W", w, l),
                        (Some(w), None) => format!("{:.1} W", w),
                        _ => gs.power_pct.map(|p| format!("{p:.0}%")).unwrap_or_else(|| "—".into()),
                    },
                );
            });
            cols[0].add_space(10.0);
            cols[0].horizontal(|ui| {
                stat_big(
                    ui,
                    palette,
                    "Dedicated VRAM",
                    &format!("{} / {}", format_bytes(gs.vram_used_bytes), format_bytes(gs.vram_total_bytes)),
                );
                ui.add_space(20.0);
                stat_big(ui, palette, "Shared memory", &format_bytes(gs.shared_used_bytes));
            });

            egui::Grid::new("gpu_spec_grid").num_columns(2).spacing([20.0, 4.0]).show(&mut cols[1], |ui| {
                spec_row(ui, palette, "Core / Mem Clock:", &match (gs.core_clock_mhz, gs.mem_clock_mhz) {
                    (Some(c), Some(m)) => format!("{} / {} MHz", c, m),
                    _ => "—".into(),
                });
                spec_row(ui, palette, "Max Boost Clocks:", &match (gs.max_core_clock_mhz, gs.max_mem_clock_mhz) {
                    (Some(c), Some(m)) => format!("{} / {} MHz", c, m),
                    _ => "—".into(),
                });
                spec_row(ui, palette, "Fan speed:", &match (gs.fan_pct, gs.fan_rpm) {
                    (Some(f), Some(rpm)) => format!("{:.0}% ({} RPM)", f, rpm),
                    (Some(f), None) => format!("{:.0}%", f),
                    _ => "—".into(),
                });
                spec_row(ui, palette, "PCIe Link:", &match (gs.pcie_gen_cur, gs.pcie_gen_max, gs.pcie_width_cur, gs.pcie_width_max) {
                    (Some(gc), Some(gm), Some(wc), Some(wm)) => format!("Gen {}/{} ×{}/{}", gc, gm, wc, wm),
                    _ => "—".into(),
                });
                spec_row(ui, palette, "Thermal limits:", &match (gs.temp_slowdown_c, gs.temp_shutdown_c) {
                    (Some(sl), Some(sh)) => format!("{} / {}", format_temp(sl, temp_unit), format_temp(sh, temp_unit)),
                    _ => "—".into(),
                });
                spec_row(ui, palette, "Mem controller:", &format!("{:.0}%", gs.mem_ctrl_pct));
                spec_row(ui, palette, "Power state:", gs.p_state.as_deref().unwrap_or("—"));
                match (gs.pcie_tx_kbps, gs.pcie_rx_kbps) {
                    (Some(tx), Some(rx)) => spec_row(ui, palette, "PCIe TX / RX:", &format!("{} / {} KB/s", tx, rx)),
                    _ => spec_row(ui, palette, "PCIe load:", &gs.pcie_pct.map(|p| format!("{p:.0}%")).unwrap_or_else(|| "—".into())),
                }
                spec_row(ui, palette, "Throttle reasons:", &if gs.throttle_reasons.is_empty() {
                    "None".to_string()
                } else {
                    gs.throttle_reasons.join(", ")
                });
                spec_row(ui, palette, "Driver version:", if g_inv.driver_version.is_empty() { "—" } else { &g_inv.driver_version });
            });
        });
    }

    let gpus = &app.inventory.gpus;
    for (i, link) in app.display_links.get().into_iter().flatten().enumerate() {
        // A second graphics card may drive a monitor without having a page of its own.
        let has_page = gpus.iter().any(|g| g.name == link.adapter);
        if has_page && link.adapter != g_inv.name {
            continue;
        }
        ui.add_space(10.0);
        card_frame(palette).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(&link.monitor).size(14.0).strong().color(palette.gpu));
                if !has_page && !link.adapter.is_empty() {
                    ui.label(RichText::new(format!("on {}", link.adapter)).size(11.5).color(palette.text_secondary));
                }
            });
            ui.add_space(6.0);
            egui::Grid::new(("display_link", i)).num_columns(2).spacing([20.0, 4.0]).show(ui, |ui| {
                for (label, value) in &link.rows {
                    spec_row(ui, palette, label, value);
                }
            });
        });
    }
}
