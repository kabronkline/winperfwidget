use crate::config::NetUnit;
use crate::format::{format_bytes, format_link_speed, format_net_rate};
use crate::ui::charts::{draw_perf_chart, ChartOptions, ChartSeries};
use crate::ui::dashboard::DashboardApp;
use crate::ui::theme::ResolvedPalette;
use crate::ui::views::cpu::{spec_row, stat_big};
use egui::RichText;

pub fn draw(app: &mut DashboardApp, ui: &mut egui::Ui, palette: &ResolvedPalette, idx: usize) {
    let Some(n_inv) = app.inventory.network.get(idx).cloned() else {
        ui.label("Network adapter not found.");
        return;
    };

    ui.horizontal(|ui| {
        ui.label(RichText::new(&n_inv.name).size(26.0).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::BOTTOM), |ui| {
            ui.label(RichText::new(&n_inv.description).size(15.5));
        });
    });

    let use_bits = matches!(app.config.telemetry.net_unit, NetUnit::AutoBits | NetUnit::Mbps);
    let factor = if use_bits { 8.0 / 1_000_000.0 } else { 1.0 / (1024.0 * 1024.0) };
    let unit_str = if use_bits { " Mbps" } else { " MB/s" };

    ui.add_space(6.0);
    ui.label(
        RichText::new(format!("Throughput ({}) — Receive solid / Send dashed", unit_str.trim()))
            .size(11.5)
            .color(palette.text_secondary),
    );

    let pts = app.active_points();
    let timestamps: Vec<u64> = pts.iter().map(|p| p.ts).collect();
    let recv_vals: Vec<f64> = pts.iter().map(|p| p.net_for(&n_inv.id).0 * factor).collect();
    let send_vals: Vec<f64> = pts.iter().map(|p| p.net_for(&n_inv.id).1 * factor).collect();
    let pkt_vals: Vec<f64> = pts.iter().map(|p| p.net_packets_ps).collect();

    let series = [
        ChartSeries {
            label: "Receive",
            values: &recv_vals,
            min_env: None,
            max_env: None,
            color: palette.net_recv,
            dashed: false,
            fill: true,
            unit: unit_str,
        },
        ChartSeries {
            label: "Send",
            values: &send_vals,
            min_env: None,
            max_env: None,
            color: palette.net_send,
            dashed: true,
            fill: false,
            unit: unit_str,
        },
    ];
    let opts = ChartOptions {
        height: 255.0,
        auto_scale: true,
        y_label_top: Some(format!("Auto{}", unit_str)),
        y_label_bottom: Some("0".into()),
        timestamps: &timestamps,
        range: app.range,
        ..Default::default()
    };
    let out = draw_perf_chart(ui, palette, &app.config.charts, &series, &opts, Some(&mut app.sync_hover_idx), &format!("net_{}", idx));
    if let Some((f, t)) = out.zoom_range {
        app.zoom_to(f, t);
    }

    ui.add_space(10.0);
    ui.label(RichText::new("Packets / sec").size(11.5).color(palette.text_secondary));
    let ps = [ChartSeries {
        label: "Packets/s",
        values: &pkt_vals,
        min_env: None,
        max_env: None,
        color: palette.accent,
        dashed: false,
        fill: true,
        unit: " pps",
    }];
    let po = ChartOptions {
        height: 100.0,
        auto_scale: true,
        timestamps: &timestamps,
        range: app.range,
        ..Default::default()
    };
    let _ = draw_perf_chart(ui, palette, &app.config.charts, &ps, &po, Some(&mut app.sync_hover_idx), &format!("net_pps_{}", idx));

    ui.add_space(14.0);
    if let Some(ns) = app.latest.as_ref().and_then(|s| s.network.iter().find(|n| n.id == n_inv.id)) {
        ui.columns(2, |cols| {
            cols[0].horizontal(|ui| {
                stat_big(ui, palette, "Send", &format_net_rate(ns.send_bps, app.config.telemetry.net_unit));
                ui.add_space(24.0);
                stat_big(ui, palette, "Receive", &format_net_rate(ns.recv_bps, app.config.telemetry.net_unit));
            });
            cols[0].add_space(10.0);
            cols[0].horizontal(|ui| {
                stat_big(ui, palette, "Session sent", &format_bytes(ns.total_sent_bytes));
                ui.add_space(24.0);
                stat_big(ui, palette, "Session received", &format_bytes(ns.total_recv_bytes));
            });
            cols[0].add_space(10.0);
            cols[0].horizontal(|ui| {
                stat_big(ui, palette, "Packets/s", &format!("{:.0}", ns.packets_per_sec));
                ui.add_space(24.0);
                stat_big(ui, palette, "Errors", &format!("{}", ns.errors));
            });

            egui::Grid::new("net_spec_grid").num_columns(2).spacing([20.0, 4.0]).show(&mut cols[1], |ui| {
                spec_row(ui, palette, "Adapter name:", &n_inv.name);
                spec_row(ui, palette, "Connection type:", &n_inv.adapter_type);
                spec_row(ui, palette, "Link speed:", &format_link_speed(ns.link_speed_bps));
                spec_row(ui, palette, "IPv4 address:", if n_inv.ipv4.is_empty() { "—" } else { &n_inv.ipv4 });
                spec_row(ui, palette, "IPv6 address:", if n_inv.ipv6.is_empty() { "—" } else { &n_inv.ipv6 });
                spec_row(ui, palette, "MAC address:", if n_inv.mac.is_empty() { "—" } else { &n_inv.mac });
            });
        });
    }
}
