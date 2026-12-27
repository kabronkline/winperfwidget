use crate::model::{HistoryRange, MetricStats};
use crate::ui::theme::{with_alpha, ResolvedPalette};
use egui::{RichText, Ui};

pub struct TimeBarAction {
    pub range_changed: Option<HistoryRange>,
    pub reset_zoom: bool,
    pub toggle_pause: bool,
    pub export_format: Option<&'static str>,
}

pub fn draw_time_bar(
    ui: &mut Ui,
    palette: &ResolvedPalette,
    current_range: HistoryRange,
    is_zoomed: bool,
    paused: bool,
    tier: &str,
    stats: Option<(&MetricStats, &str)>,
    show_stats_badges: bool,
) -> TimeBarAction {
    let mut act = TimeBarAction {
        range_changed: None,
        reset_zoom: false,
        toggle_pause: false,
        export_format: None,
    };

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for r in HistoryRange::ALL {
            let selected = r == current_range && !is_zoomed;
            let btn = egui::Button::new(
                RichText::new(r.label())
                    .size(11.5)
                    .color(if selected { palette.accent } else { palette.text_primary }),
            )
            .fill(if selected {
                with_alpha(palette.accent, if palette.is_dark { 0.24 } else { 0.14 })
            } else {
                palette.bg_elevated
            })
            .stroke(egui::Stroke::new(
                1.0_f32,
                if selected { palette.accent } else { palette.border },
            ))
            .min_size(egui::vec2(30.0, 22.0));
            if ui.add(btn).clicked() {
                act.range_changed = Some(r);
            }
        }

        if is_zoomed {
            if ui
                .button(RichText::new("Reset Zoom").size(11.0).color(palette.warn))
                .clicked()
            {
                act.reset_zoom = true;
            }
        }

        ui.separator();

        let pause_lbl = if paused { "▶ Resume" } else { "⏸ Live" };
        let pause_col = if paused { palette.warn } else { palette.disk };
        if ui
            .button(RichText::new(pause_lbl).size(11.0).color(pause_col))
            .clicked()
        {
            act.toggle_pause = true;
        }

        if !tier.is_empty() {
            ui.label(
                RichText::new(format!("({})", tier))
                    .size(10.5)
                    .color(palette.text_secondary),
            );
        }

        if show_stats_badges {
            if let Some((st, unit)) = stats {
                ui.separator();
                for (lbl, val) in [
                    ("Min", st.min),
                    ("Avg", st.avg),
                    ("Max", st.max),
                    ("P95", st.p95),
                ] {
                    ui.label(
                        RichText::new(format!("{} {:.1}{}", lbl, val, unit))
                            .size(11.0)
                            .color(palette.text_secondary),
                    );
                }
            }
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .button(RichText::new("JSON").size(11.0))
                .on_hover_text("Export current window as JSON")
                .clicked()
            {
                act.export_format = Some("json");
            }
            if ui
                .button(RichText::new("CSV").size(11.0))
                .on_hover_text("Export current window as CSV")
                .clicked()
            {
                act.export_format = Some("csv");
            }
        });
    });

    act
}
