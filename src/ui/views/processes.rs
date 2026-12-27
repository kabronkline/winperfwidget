use crate::format::{format_bytes, format_rate_bytes};
use crate::ui::dashboard::DashboardApp;
use crate::ui::theme::{with_alpha, ResolvedPalette};
use egui::{Rect, RichText, Sense, Vec2};

pub fn draw(app: &mut DashboardApp, ui: &mut egui::Ui, palette: &ResolvedPalette) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Top Processes").size(26.0).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut app.proc_search)
                    .hint_text("Filter by process name...")
                    .desired_width(210.0),
            );
        });
    });

    ui.add_space(10.0);
    let Some(s) = &app.latest else {
        ui.label("Waiting for telemetry...");
        return;
    };

    let query = app.proc_search.to_lowercase();
    let mut rows: Vec<_> = s
        .top_processes
        .iter()
        .filter(|p| query.is_empty() || p.name.to_lowercase().contains(&query))
        .cloned()
        .collect();

    rows.sort_by(|a, b| {
        let ord = match app.proc_sort_col {
            0 => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            1 => a.pid.cmp(&b.pid),
            2 => a.cpu_pct.partial_cmp(&b.cpu_pct).unwrap_or(std::cmp::Ordering::Equal),
            3 => a.mem_bytes.cmp(&b.mem_bytes),
            4 => (a.io_read_bps + a.io_write_bps)
                .partial_cmp(&(b.io_read_bps + b.io_write_bps))
                .unwrap_or(std::cmp::Ordering::Equal),
            5 => a.threads.cmp(&b.threads),
            _ => a.handles.cmp(&b.handles),
        };
        if app.proc_sort_desc { ord.reverse() } else { ord }
    });

    let max_mem = rows.iter().map(|r| r.mem_bytes).max().unwrap_or(1).max(1) as f64;

    egui::Grid::new("proc_table")
        .num_columns(7)
        .striped(true)
        .spacing([18.0, 6.0])
        .show(ui, |ui| {
            for (idx, lbl) in ["Process", "PID", "CPU %", "Memory", "Disk I/O", "Threads", "Handles"]
                .iter()
                .enumerate()
            {
                let arrow = if app.proc_sort_col == idx {
                    if app.proc_sort_desc { " ▼" } else { " ▲" }
                } else {
                    ""
                };
                if ui
                    .button(RichText::new(format!("{}{}", lbl, arrow)).size(12.0).strong())
                    .clicked()
                {
                    if app.proc_sort_col == idx {
                        app.proc_sort_desc = !app.proc_sort_desc;
                    } else {
                        app.proc_sort_col = idx;
                        app.proc_sort_desc = true;
                    }
                }
            }
            ui.end_row();

            for p in &rows {
                ui.label(RichText::new(&p.name).size(12.0));
                ui.label(RichText::new(format!("{}", p.pid)).size(11.5).monospace().color(palette.text_secondary));

                // CPU with inline heat tint
                let cpu_col = if p.cpu_pct >= 25.0 { palette.crit } else if p.cpu_pct >= 8.0 { palette.warn } else { palette.cpu };
                ui.label(RichText::new(format!("{:.1}%", p.cpu_pct)).size(12.0).color(cpu_col).monospace());

                // Memory with subtle proportional bar
                let frac = (p.mem_bytes as f64 / max_mem) as f32;
                let (mr, _) = ui.allocate_exact_size(Vec2::new(105.0, 18.0), Sense::hover());
                ui.painter().rect_filled(mr, 3.0, palette.bg_elevated);
                ui.painter().rect_filled(
                    Rect::from_min_size(mr.min, Vec2::new(mr.width() * frac, mr.height())),
                    3.0,
                    with_alpha(palette.memory, 0.30),
                );
                ui.painter().text(
                    mr.center(),
                    egui::Align2::CENTER_CENTER,
                    format_bytes(p.mem_bytes),
                    egui::FontId::proportional(11.0),
                    palette.text_primary,
                );

                ui.label(
                    RichText::new(format_rate_bytes(p.io_read_bps + p.io_write_bps))
                        .size(11.5)
                        .color(palette.text_secondary),
                );
                ui.label(RichText::new(format!("{}", p.threads)).size(11.5).monospace());
                ui.label(RichText::new(format!("{}", p.handles)).size(11.5).monospace());
                ui.end_row();
            }
        });
}
