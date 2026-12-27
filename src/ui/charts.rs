use crate::config::{ChartStyle, ChartsConfig};
use crate::format::{format_date_short, format_time_hhmm, format_time_hhmmss};
use crate::model::{HistoryRange, SpikeEvent, SpikeSeverity};
use crate::ui::theme::{with_alpha, ResolvedPalette};
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};

#[derive(Clone)]
pub struct ChartSeries<'a> {
    pub label: &'a str,
    pub values: &'a [f64],
    pub min_env: Option<&'a [f64]>,
    pub max_env: Option<&'a [f64]>,
    pub color: Color32,
    pub dashed: bool,
    pub fill: bool,
    pub unit: &'a str,
}

pub struct ChartOptions<'a> {
    pub height: f32,
    pub y_min: f64,
    pub y_max: f64,
    pub auto_scale: bool,
    pub y_label_top: Option<String>,
    pub y_label_bottom: Option<String>,
    pub timestamps: &'a [u64],
    pub range: HistoryRange,
    pub warn_line: Option<f64>,
    pub crit_line: Option<f64>,
    pub spikes: &'a [SpikeEvent],
    pub compact: bool,
    pub style_override: Option<ChartStyle>,
    pub show_axes: bool,
    pub border_color: Option<Color32>,
    pub corner_badge: Option<String>,
}

impl<'a> Default for ChartOptions<'a> {
    fn default() -> Self {
        Self {
            height: 180.0,
            y_min: 0.0,
            y_max: 100.0,
            auto_scale: false,
            y_label_top: None,
            y_label_bottom: None,
            timestamps: &[],
            range: HistoryRange::M1,
            warn_line: None,
            crit_line: None,
            spikes: &[],
            compact: false,
            style_override: None,
            show_axes: true,
            border_color: None,
            corner_badge: None,
        }
    }
}

pub struct ChartOutput {
    pub clicked: bool,
    pub zoom_range: Option<(u64, u64)>,
    pub reset_zoom: bool,
}

/// Draw a sleek Task-Manager-style mini sparkline in sidebar thumbnails & flyout cards.
pub fn draw_sparkline(
    painter: &egui::Painter,
    rect: Rect,
    values: &[f64],
    y_max: f64,
    color: Color32,
    bg: Color32,
    border: Color32,
    fill_alpha: f32,
) {
    painter.rect_filled(rect, 2.0, bg);
    // Subtle internal gridlines (3 horizontal, 4 vertical like ref.png)
    let grid_c = with_alpha(color, 0.16);
    for i in 1..4 {
        let fy = rect.top() + rect.height() * (i as f32 / 4.0);
        painter.line_segment([Pos2::new(rect.left(), fy), Pos2::new(rect.right(), fy)], Stroke::new(0.7_f32, grid_c));
    }
    for i in 1..5 {
        let fx = rect.left() + rect.width() * (i as f32 / 5.0);
        painter.line_segment([Pos2::new(fx, rect.top()), Pos2::new(fx, rect.bottom())], Stroke::new(0.7_f32, grid_c));
    }

    if values.len() >= 2 {
        let ymax = y_max.max(1e-6);
        let n = values.len();
        let mut pts = Vec::with_capacity(n);
        for (i, &v) in values.iter().enumerate() {
            let t = i as f32 / (n - 1) as f32;
            let norm = (v / ymax).clamp(0.0, 1.0) as f32;
            pts.push(Pos2::new(
                rect.left() + t * rect.width(),
                rect.bottom() - norm * (rect.height() - 1.5),
            ));
        }

        // Fill triangles under polyline
        let fill_c = with_alpha(color, fill_alpha.clamp(0.05, 0.55));
        let mut mesh = egui::Mesh::default();
        let base_y = rect.bottom();
        for w in pts.windows(2) {
            let i0 = mesh.vertices.len() as u32;
            mesh.colored_vertex(w[0], fill_c);
            mesh.colored_vertex(w[1], fill_c);
            mesh.colored_vertex(Pos2::new(w[1].x, base_y), fill_c);
            mesh.colored_vertex(Pos2::new(w[0].x, base_y), fill_c);
            mesh.add_triangle(i0, i0 + 1, i0 + 2);
            mesh.add_triangle(i0, i0 + 2, i0 + 3);
        }
        painter.add(Shape::mesh(mesh));
        painter.add(Shape::line(pts, Stroke::new(1.15_f32, color)));
    }

    painter.rect_stroke(rect, 2.0, Stroke::new(1.0_f32, border));
}

/// Full interactive high-DPI telemetry chart with Area/Spline/Line/Step/Bars, Min/Max envelope,
/// gridlines, threshold lines, spike markers, synchronized crosshair, and drag-to-zoom.
pub fn draw_perf_chart(
    ui: &mut Ui,
    palette: &ResolvedPalette,
    cfg: &ChartsConfig,
    series: &[ChartSeries<'_>],
    opts: &ChartOptions<'_>,
    sync_hover_idx: Option<&mut Option<usize>>,
    id_salt: &str,
) -> ChartOutput {
    let mut output = ChartOutput {
        clicked: false,
        zoom_range: None,
        reset_zoom: false,
    };

    let avail_w = ui.available_width().max(80.0);
    let desired = Vec2::new(avail_w, opts.height.max(54.0));
    let (full_rect, resp) = ui.allocate_exact_size(desired, Sense::click_and_drag());
    output.clicked = resp.clicked();
    output.reset_zoom = resp.double_clicked();

    let pad_top = if !opts.compact && opts.show_axes && opts.y_label_top.is_some() { 15.0 } else { 2.0 };
    let pad_bot = if !opts.compact && opts.show_axes && !opts.timestamps.is_empty() { 16.0 } else { 2.0 };
    let rect = Rect::from_min_max(
        Pos2::new(full_rect.left() + 1.0, full_rect.top() + pad_top),
        Pos2::new(full_rect.right() - 1.0, full_rect.bottom() - pad_bot),
    );

    let painter = ui.painter_at(full_rect);
    let primary_color = series.first().map(|s| s.color).unwrap_or(palette.accent);
    let bd_color = opts.border_color.unwrap_or_else(|| with_alpha(primary_color, 0.55));

    // Chart background
    painter.rect_filled(rect, 2.0, palette.bg_surface);

    // Compute Y range
    let (y_min, y_max) = if opts.auto_scale {
        let mut max_v = 0.0f64;
        for s in series {
            for &v in s.values {
                if v.is_finite() && v > max_v {
                    max_v = v;
                }
            }
            if let Some(mx) = s.max_env {
                for &v in mx {
                    if v.is_finite() && v > max_v {
                        max_v = v;
                    }
                }
            }
        }
        let nice = if max_v <= 1e-6 { 1.0 } else { max_v * 1.15 };
        (opts.y_min, nice)
    } else {
        (opts.y_min, opts.y_max.max(opts.y_min + 1e-6))
    };
    let y_span = (y_max - y_min).max(1e-6);

    // Gridlines
    if cfg.show_gridlines {
        let rows = cfg.grid_density.clamp(2, 8) as usize;
        let cols = if opts.compact { 4 } else { (rows * 2).min(12) };
        let grid_c = with_alpha(primary_color, if palette.is_dark { 0.14 } else { 0.18 });
        for i in 1..rows {
            let fy = rect.top() + rect.height() * (i as f32 / rows as f32);
            painter.line_segment([Pos2::new(rect.left(), fy), Pos2::new(rect.right(), fy)], Stroke::new(0.8_f32, grid_c));
        }
        for i in 1..cols {
            let fx = rect.left() + rect.width() * (i as f32 / cols as f32);
            painter.line_segment([Pos2::new(fx, rect.top()), Pos2::new(fx, rect.bottom())], Stroke::new(0.8_f32, grid_c));
        }
    }

    // Threshold lines
    if cfg.show_thresholds {
        if let Some(warn) = opts.warn_line {
            let norm = ((warn - y_min) / y_span) as f32;
            if (0.0..=1.0).contains(&norm) {
                let py = rect.bottom() - norm * rect.height();
                draw_dashed_line(&painter, Pos2::new(rect.left(), py), Pos2::new(rect.right(), py), Stroke::new(1.0_f32, with_alpha(palette.warn, 0.72)), 5.0);
            }
        }
        if let Some(crit) = opts.crit_line {
            let norm = ((crit - y_min) / y_span) as f32;
            if (0.0..=1.0).contains(&norm) {
                let py = rect.bottom() - norm * rect.height();
                draw_dashed_line(&painter, Pos2::new(rect.left(), py), Pos2::new(rect.right(), py), Stroke::new(1.0_f32, with_alpha(palette.crit, 0.78)), 5.0);
            }
        }
    }

    let chart_style = opts.style_override.unwrap_or(cfg.style);
    let max_len = series.iter().map(|s| s.values.len()).max().unwrap_or(0);

    let y_of = |v: f64| -> f32 {
        let norm = ((v - y_min) / y_span).clamp(0.0, 1.0) as f32;
        rect.bottom() - norm * (rect.height() - 1.5)
    };
    let x_of = |i: usize, len: usize| -> f32 {
        if len <= 1 {
            rect.right()
        } else {
            rect.left() + (i as f32 / (len - 1) as f32) * rect.width()
        }
    };

    // Draw series (clipped inside chart rect)
    let clip = painter.with_clip_rect(rect);
    for s in series {
        let n = s.values.len();
        if n < 2 {
            continue;
        }

        // Optional Min/Max envelope band for aggregated 10s/60s history buckets
        if let (Some(mins), Some(maxs)) = (s.min_env, s.max_env) {
            if mins.len() == n && maxs.len() == n {
                let env_c = with_alpha(s.color, if palette.is_dark { 0.14 } else { 0.12 });
                let mut mesh = egui::Mesh::default();
                for i in 0..(n - 1) {
                    let x0 = x_of(i, n);
                    let x1 = x_of(i + 1, n);
                    let i0 = mesh.vertices.len() as u32;
                    mesh.colored_vertex(Pos2::new(x0, y_of(maxs[i])), env_c);
                    mesh.colored_vertex(Pos2::new(x1, y_of(maxs[i + 1])), env_c);
                    mesh.colored_vertex(Pos2::new(x1, y_of(mins[i + 1])), env_c);
                    mesh.colored_vertex(Pos2::new(x0, y_of(mins[i])), env_c);
                    mesh.add_triangle(i0, i0 + 1, i0 + 2);
                    mesh.add_triangle(i0, i0 + 2, i0 + 3);
                }
                clip.add(Shape::mesh(mesh));
            }
        }

        if chart_style == ChartStyle::Bars {
            let bw = (rect.width() / n as f32 * 0.72).max(1.5);
            let bar_c = with_alpha(s.color, if s.fill { 0.75 } else { 0.9 });
            for (i, &v) in s.values.iter().enumerate() {
                let cx = x_of(i, n);
                let top = y_of(v);
                clip.rect_filled(
                    Rect::from_min_max(Pos2::new(cx - bw * 0.5, top), Pos2::new(cx + bw * 0.5, rect.bottom())),
                    0.0,
                    bar_c,
                );
            }
            continue;
        }

        let mut pts: Vec<Pos2> = Vec::with_capacity(n);
        for (i, &v) in s.values.iter().enumerate() {
            pts.push(Pos2::new(x_of(i, n), y_of(v)));
        }

        let draw_pts = match chart_style {
            ChartStyle::Step => {
                let mut sp = Vec::with_capacity(n * 2);
                sp.push(pts[0]);
                for w in pts.windows(2) {
                    sp.push(Pos2::new(w[1].x, w[0].y));
                    sp.push(w[1]);
                }
                sp
            }
            ChartStyle::Spline if pts.len() >= 3 && pts.len() <= 240 => catmull_rom_smooth(&pts, 4),
            _ => pts,
        };

        if s.fill && chart_style != ChartStyle::Line && !s.dashed {
            let fill_c = with_alpha(s.color, cfg.fill_opacity.clamp(0.04, 0.55));
            let mut mesh = egui::Mesh::default();
            let base_y = rect.bottom();
            for w in draw_pts.windows(2) {
                let i0 = mesh.vertices.len() as u32;
                mesh.colored_vertex(w[0], fill_c);
                mesh.colored_vertex(w[1], fill_c);
                mesh.colored_vertex(Pos2::new(w[1].x, base_y), fill_c);
                mesh.colored_vertex(Pos2::new(w[0].x, base_y), fill_c);
                mesh.add_triangle(i0, i0 + 1, i0 + 2);
                mesh.add_triangle(i0, i0 + 2, i0 + 3);
            }
            clip.add(Shape::mesh(mesh));
        }

        let stroke = Stroke::new(
            if opts.compact { 1.15 } else { cfg.line_width.clamp(0.8, 3.5) },
            s.color,
        );
        if s.dashed {
            draw_dashed_polyline(&clip, &draw_pts, stroke, 5.0);
        } else {
            clip.add(Shape::line(draw_pts, stroke));
        }
    }

    // Spike event markers along top edge
    if !opts.spikes.is_empty() && opts.timestamps.len() >= 2 {
        let t0 = *opts.timestamps.first().unwrap_or(&0) as f64;
        let t1 = *opts.timestamps.last().unwrap_or(&1) as f64;
        let tspan = (t1 - t0).max(1.0);
        for sp in opts.spikes {
            let frac = ((sp.ts as f64 - t0) / tspan).clamp(0.0, 1.0) as f32;
            let sx = rect.left() + frac * rect.width();
            let sc = if sp.severity == SpikeSeverity::Critical { palette.crit } else { palette.warn };
            clip.circle_filled(Pos2::new(sx, rect.top() + 5.0), 3.2, sc);
        }
    }

    // Outer border (matching ref.png crisp border)
    painter.rect_stroke(rect, 2.0, Stroke::new(1.0_f32, bd_color));

    // Optional compact corner badge (e.g., core # or % on hover/compact tiles)
    if let Some(badge) = &opts.corner_badge {
        painter.text(
            Pos2::new(rect.left() + 4.0, rect.top() + 2.5),
            Align2::LEFT_TOP,
            badge,
            FontId::proportional(9.5),
            with_alpha(palette.text_secondary, 0.9),
        );
    }

    // Axis labels
    if !opts.compact && opts.show_axes && cfg.show_axis_labels {
        if let Some(top_lbl) = &opts.y_label_top {
            painter.text(
                Pos2::new(rect.right(), rect.top() - 2.0),
                Align2::RIGHT_BOTTOM,
                top_lbl,
                FontId::proportional(10.5),
                palette.text_secondary,
            );
        }
        if let Some(bot_lbl) = &opts.y_label_bottom {
            painter.text(
                Pos2::new(rect.left(), rect.bottom() + 2.0),
                Align2::LEFT_TOP,
                bot_lbl,
                FontId::proportional(10.5),
                palette.text_secondary,
            );
        }
        if opts.timestamps.len() >= 2 {
            let t0 = opts.timestamps[0];
            let t1 = *opts.timestamps.last().unwrap_or(&t0);
            let fmt = |t: u64| match opts.range {
                HistoryRange::M1 | HistoryRange::M5 => format_time_hhmmss(t),
                HistoryRange::M15 | HistoryRange::H1 | HistoryRange::H6 | HistoryRange::H24 => format_time_hhmm(t),
                HistoryRange::D7 => format_date_short(t),
            };
            painter.text(
                Pos2::new(rect.left(), rect.bottom() + 2.0),
                Align2::LEFT_TOP,
                fmt(t0),
                FontId::proportional(10.0),
                palette.text_secondary,
            );
            painter.text(
                Pos2::new(rect.right(), rect.bottom() + 2.0),
                Align2::RIGHT_TOP,
                fmt(t1),
                FontId::proportional(10.0),
                palette.text_secondary,
            );
        }
    }

    // Drag-to-zoom brush selection
    let drag_id = ui.make_persistent_id(format!("chart_drag_{}", id_salt));
    if !opts.compact && opts.timestamps.len() >= 4 {
        if resp.drag_started() {
            if let Some(pos) = resp.interact_pointer_pos() {
                ui.memory_mut(|m| m.data.insert_temp(drag_id, pos.x));
            }
        }
        if resp.dragged() {
            if let (Some(start_x), Some(cur_pos)) = (
                ui.memory(|m| m.data.get_temp::<f32>(drag_id)),
                resp.interact_pointer_pos(),
            ) {
                let x0 = start_x.min(cur_pos.x).clamp(rect.left(), rect.right());
                let x1 = start_x.max(cur_pos.x).clamp(rect.left(), rect.right());
                if (x1 - x0) > 6.0 {
                    let sel = Rect::from_min_max(Pos2::new(x0, rect.top()), Pos2::new(x1, rect.bottom()));
                    painter.rect_filled(sel, 0.0, with_alpha(palette.accent, 0.18));
                    painter.rect_stroke(sel, 0.0, Stroke::new(1.0_f32, palette.accent));
                }
            }
        }
        if resp.drag_stopped() {
            if let (Some(start_x), Some(end_pos)) = (
                ui.memory_mut(|m| {
                    let v = m.data.get_temp::<f32>(drag_id);
                    m.data.remove::<f32>(drag_id);
                    v
                }),
                resp.interact_pointer_pos(),
            ) {
                let x0 = start_x.min(end_pos.x).clamp(rect.left(), rect.right());
                let x1 = start_x.max(end_pos.x).clamp(rect.left(), rect.right());
                if (x1 - x0) > 16.0 {
                    let f0 = ((x0 - rect.left()) / rect.width()).clamp(0.0, 1.0);
                    let f1 = ((x1 - rect.left()) / rect.width()).clamp(0.0, 1.0);
                    let n = opts.timestamps.len();
                    let i0 = ((f0 * (n - 1) as f32).floor() as usize).min(n - 1);
                    let i1 = ((f1 * (n - 1) as f32).ceil() as usize).min(n - 1);
                    if i1 > i0 {
                        output.zoom_range = Some((opts.timestamps[i0], opts.timestamps[i1]));
                    }
                }
            }
        }
    }

    // Hover crosshair (with optional synchronization across 24 CPU cores!)
    let mut local_hover_idx: Option<usize> = None;
    let is_directly_hovered = resp.hovered();
    if is_directly_hovered && max_len >= 2 {
        if let Some(pos) = resp.hover_pos() {
            let frac = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            let idx = ((frac * (max_len - 1) as f32).round() as usize).min(max_len - 1);
            local_hover_idx = Some(idx);
        }
    }

    let active_idx = if let Some(shared) = sync_hover_idx {
        if cfg.sync_crosshair && is_directly_hovered {
            *shared = local_hover_idx;
        }
        if cfg.sync_crosshair { *shared } else { local_hover_idx }
    } else {
        local_hover_idx
    };

    if let Some(idx) = active_idx {
        if max_len >= 2 && idx < max_len {
            let cx = x_of(idx, max_len);
            painter.line_segment(
                [Pos2::new(cx, rect.top()), Pos2::new(cx, rect.bottom())],
                Stroke::new(1.0_f32, with_alpha(palette.text_primary, 0.45)),
            );
            for s in series {
                if idx < s.values.len() {
                    let cy = y_of(s.values[idx]);
                    painter.circle_filled(Pos2::new(cx, cy), if opts.compact { 2.5 } else { 3.5 }, s.color);
                }
            }
            if opts.compact && is_directly_hovered {
                if let Some(s) = series.first() {
                    if idx < s.values.len() {
                        painter.text(
                            Pos2::new(rect.right() - 3.0, rect.top() + 2.5),
                            Align2::RIGHT_TOP,
                            format!("{:.0}{}", s.values[idx], s.unit),
                            FontId::proportional(9.5),
                            palette.text_primary,
                        );
                    }
                }
            } else if !opts.compact && is_directly_hovered {
                egui::show_tooltip_at_pointer(
                    ui.ctx(),
                    ui.layer_id(),
                    egui::Id::new(format!("tt_{}", id_salt)),
                    |ui| {
                        if let Some(&ts) = opts.timestamps.get(idx) {
                            ui.label(
                                egui::RichText::new(format_time_hhmmss(ts))
                                    .size(11.0)
                                    .color(palette.text_secondary),
                            );
                        }
                        for s in series {
                            if let Some(&val) = s.values.get(idx) {
                                ui.horizontal(|ui| {
                                    let (dr, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                                    ui.painter().circle_filled(dr.center(), 3.5, s.color);
                                    ui.label(format!("{}: {:.1}{}", s.label, val, s.unit));
                                });
                            }
                        }
                    },
                );
            }
        }
    }

    output
}

fn draw_dashed_line(painter: &egui::Painter, a: Pos2, b: Pos2, stroke: Stroke, dash: f32) {
    let dir = b - a;
    let len = dir.length();
    if len <= 1.0 {
        return;
    }
    let step = dir / len;
    let mut dist = 0.0f32;
    while dist < len {
        let p0 = a + step * dist;
        let p1 = a + step * (dist + dash).min(len);
        painter.line_segment([p0, p1], stroke);
        dist += dash * 2.0;
    }
}

fn draw_dashed_polyline(painter: &egui::Painter, pts: &[Pos2], stroke: Stroke, dash: f32) {
    for w in pts.windows(2) {
        draw_dashed_line(painter, w[0], w[1], stroke, dash);
    }
}

fn catmull_rom_smooth(pts: &[Pos2], subdiv: usize) -> Vec<Pos2> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut out = Vec::with_capacity(pts.len() * subdiv);
    for i in 0..(pts.len() - 1) {
        let p0 = if i == 0 { pts[0] } else { pts[i - 1] };
        let p1 = pts[i];
        let p2 = pts[i + 1];
        let p3 = if i + 2 < pts.len() { pts[i + 2] } else { pts[pts.len() - 1] };
        for s in 0..subdiv {
            let t = s as f32 / subdiv as f32;
            let t2 = t * t;
            let t3 = t2 * t;
            let x = 0.5
                * ((2.0 * p1.x)
                    + (-p0.x + p2.x) * t
                    + (2.0 * p0.x - 5.0 * p1.x + 4.0 * p2.x - p3.x) * t2
                    + (-p0.x + 3.0 * p1.x - 3.0 * p2.x + p3.x) * t3);
            let y = 0.5
                * ((2.0 * p1.y)
                    + (-p0.y + p2.y) * t
                    + (2.0 * p0.y - 5.0 * p1.y + 4.0 * p2.y - p3.y) * t2
                    + (-p0.y + 3.0 * p1.y - 3.0 * p2.y + p3.y) * t3);
            out.push(Pos2::new(x, y));
        }
    }
    out.push(*pts.last().unwrap());
    out
}
