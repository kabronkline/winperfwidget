use crate::config::{
    parse_hex_rgb, rgb_to_hex, AppConfig, ChartStyle, CpuViewMode, DensityMode, FlyoutSize,
    FontChoice, NetUnit, PillAnchor, PillClickAction, PillMetricStyle, ResourceMode, SurfaceStyle,
    TempUnit, ThemeMode, THEME_PRESETS,
};
use crate::ui::dashboard::DashboardApp;
use crate::ui::theme::{card_frame, with_alpha, ResolvedPalette};
use egui::{Color32, RichText, Sense, Vec2};

const TABS: &[&str] = &[
    "Profiles & Presets",
    "Taskbar",
    "Theme & Colors",
    "Charts & Telemetry",
    "Layout & Quick View",
    "Alerts & Thresholds",
    "About & Privacy",
];

pub fn draw(app: &mut DashboardApp, ui: &mut egui::Ui, palette: &ResolvedPalette) {
    ui.label(RichText::new("Customize Studio").size(26.0).strong());
    ui.label(
        RichText::new("Every change applies live to the taskbar, the quick view and this window.")
            .size(12.0)
            .color(palette.text_secondary),
    );
    ui.add_space(10.0);

    ui.horizontal_wrapped(|ui| {
        for (i, t) in TABS.iter().enumerate() {
            let sel = app.customize_tab == i;
            let btn = egui::Button::new(
                RichText::new(*t)
                    .size(12.0)
                    .color(if sel { palette.accent } else { palette.text_primary }),
            )
            .fill(if sel { with_alpha(palette.accent, 0.16) } else { palette.bg_elevated })
            .stroke(egui::Stroke::new(1.0_f32, if sel { palette.accent } else { palette.border }));
            if ui.add(btn).clicked() {
                app.customize_tab = i;
            }
        }
    });

    ui.add_space(12.0);
    let mut changed = false;

    match app.customize_tab {
        0 => changed |= draw_profiles_tab(app, ui, palette),
        1 => changed |= draw_pill_tab(app, ui, palette),
        2 => changed |= draw_theme_tab(app, ui, palette),
        3 => changed |= draw_charts_tab(app, ui, palette),
        4 => changed |= draw_layout_tab(app, ui, palette),
        5 => changed |= draw_alerts_tab(app, ui, palette),
        _ => draw_about_tab(app, ui, palette),
    }

    if changed {
        app.send_config();
    }
}

fn draw_profiles_tab(app: &mut DashboardApp, ui: &mut egui::Ui, palette: &ResolvedPalette) -> bool {
    let mut changed = false;

    card_frame(palette).show(ui, |ui| {
        ui.label(RichText::new("Theme Presets").size(14.0).strong());
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            for p in THEME_PRESETS {
                let selected = app.config.theme.preset_id == p.id;
                let (bg_r, bg_g, bg_b) = parse_hex_rgb(p.bg_surface);
                let (cpu_r, cpu_g, cpu_b) = parse_hex_rgb(p.cpu);
                let (mem_r, mem_g, mem_b) = parse_hex_rgb(p.memory);
                let (gpu_r, gpu_g, gpu_b) = parse_hex_rgb(p.gpu);

                let resp = egui::Frame::none()
                    .fill(Color32::from_rgb(bg_r, bg_g, bg_b))
                    .stroke(egui::Stroke::new(
                        if selected { 2.0 } else { 1.0_f32 },
                        if selected { palette.accent } else { palette.border },
                    ))
                    .rounding(egui::Rounding::same(8.0))
                    .inner_margin(egui::Margin::same(10.0))
                    .show(ui, |ui| {
                        ui.set_min_width(168.0);
                        let txt_c = if p.is_dark { Color32::WHITE } else { Color32::from_rgb(24, 24, 27) };
                        ui.label(RichText::new(p.name).size(12.5).strong().color(txt_c));
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            for (r, g, b) in [(cpu_r, cpu_g, cpu_b), (mem_r, mem_g, mem_b), (gpu_r, gpu_g, gpu_b)] {
                                let (sr, _) = ui.allocate_exact_size(Vec2::new(28.0, 8.0), Sense::hover());
                                ui.painter().rect_filled(sr, 3.0, Color32::from_rgb(r, g, b));
                            }
                        });
                    });
                if ui
                    .interact(resp.response.rect, ui.make_persistent_id(format!("preset_{}", p.id)), Sense::click())
                    .clicked()
                {
                    app.config.apply_preset(p.id);
                    changed = true;
                }
            }
        });
    });

    ui.add_space(10.0);

    card_frame(palette).show(ui, |ui| {
        ui.label(RichText::new("Workspace Profiles").size(14.0).strong());
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            for (id, label) in [
                ("task-manager-plus", "Default (Task Manager+)"),
                ("gaming-hud", "Gaming HUD"),
                ("dev-server", "Dev & Server Monitor"),
                ("minimal-pill", "Minimalist"),
            ] {
                if ui.button(label).clicked() {
                    app.config.apply_builtin_workspace(id);
                    app.set_toast(format!("Applied {}", label));
                    changed = true;
                }
            }
        });

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut app.new_profile_name)
                    .hint_text("Save current setup as profile...")
                    .desired_width(220.0),
            );
            if ui.button("Save Profile").clicked() {
                let name = app.new_profile_name.clone();
                app.config.save_custom_profile(name);
                app.new_profile_name.clear();
                app.set_toast("Profile saved");
                changed = true;
            }
        });

        if !app.config.profiles.is_empty() {
            ui.add_space(6.0);
            let mut load_id = None;
            let mut del_id = None;
            for pr in &app.config.profiles {
                ui.horizontal(|ui| {
                    ui.label(&pr.name);
                    if ui.small_button("Load").clicked() {
                        load_id = Some(pr.id.clone());
                    }
                    if ui.small_button("Delete").clicked() {
                        del_id = Some(pr.id.clone());
                    }
                });
            }
            if let Some(id) = load_id {
                app.config.apply_builtin_workspace(&id);
                changed = true;
            }
            if let Some(id) = del_id {
                app.config.delete_profile(&id);
                changed = true;
            }
        }
    });

    ui.add_space(10.0);

    card_frame(palette).show(ui, |ui| {
        ui.label(RichText::new("Backup & Reset").size(14.0).strong());
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button("Export Config JSON...").clicked() {
                if let Ok(json) = app.config.export_json() {
                    if let Some(path) = rfd::FileDialog::new()
                        .set_file_name("winperfwidget-config.json")
                        .add_filter("JSON", &["json"])
                        .save_file()
                    {
                        let _ = std::fs::write(&path, json);
                        app.set_toast("Config exported");
                    }
                }
            }
            if ui.button("Import Config JSON...").clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("JSON", &["json"])
                    .pick_file()
                {
                    if let Ok(raw) = std::fs::read_to_string(&path) {
                        if let Ok(cfg) = AppConfig::import_json(&raw) {
                            app.config = cfg;
                            app.set_toast("Config imported");
                            changed = true;
                        } else {
                            app.set_toast("Invalid config JSON");
                        }
                    }
                }
            }
            if ui
                .button(RichText::new("Reset All Defaults").color(palette.crit))
                .clicked()
            {
                app.config = AppConfig::default();
                app.set_toast("Defaults restored");
                changed = true;
            }
        });
    });

    changed
}

fn draw_pill_tab(app: &mut DashboardApp, ui: &mut egui::Ui, palette: &ResolvedPalette) -> bool {
    let mut changed = false;
    card_frame(palette).show(ui, |ui| {
        ui.label(RichText::new("Readings on the Taskbar").size(14.0).strong());
        ui.add_space(6.0);
        changed |= ui.checkbox(&mut app.config.pill.enabled, "Show readings on the taskbar").changed();
        if app.config.pill.anchor != PillAnchor::Floating {
            changed |= ui
                .checkbox(&mut app.config.pill.follow_widgets_button, "Hide them while Widgets is turned off in Windows, like Weather")
                .changed();
        }
        let widgets_button = app.latest.as_ref().is_none_or(|s| s.system.widgets_button);
        if app.config.pill.is_off_with_widgets(widgets_button) {
            ui.label(
                RichText::new("The readings are hidden now, because Widgets is turned off in Windows (Settings → Personalization → Taskbar).")
                    .size(11.0)
                    .color(palette.text_secondary),
            );
        }
        changed |= ui.checkbox(&mut app.config.pill.auto_hide_fullscreen, "Auto-hide in fullscreen apps / games").changed();
        if crate::telemetry::system_state::is_msix_packaged() {
            ui.horizontal(|ui| {
                ui.label("Launch on Windows startup:");
                if ui.button("Manage in Windows Startup Apps ↗").clicked() {
                    crate::telemetry::system_state::open_uri("ms-settings:startupapps");
                }
            });
        } else {
            changed |= ui.checkbox(&mut app.config.telemetry.launch_at_startup, "Launch on Windows startup").changed();
        }
        changed |= ui.checkbox(&mut app.config.pill.open_on_hover, "Open the quick view on hover").changed();
        if app.config.pill.open_on_hover {
            changed |= ui.add(egui::Slider::new(&mut app.config.pill.hover_delay_ms, 100..=900).text("Hover delay (ms)")).changed();
        }

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Anchor:");
            for (a, lbl) in [
                (PillAnchor::Left, "Left (Next to Weather)"),
                (PillAnchor::CenterLeft, "Center-Left"),
                (PillAnchor::Right, "Right (Near Tray)"),
                (PillAnchor::Floating, "Floating (Drag anywhere)"),
            ] {
                if ui.selectable_label(app.config.pill.anchor == a, lbl).clicked() {
                    app.config.pill.anchor = a;
                    changed = true;
                }
            }
        });

        ui.horizontal(|ui| {
            ui.label("A click opens:");
            for (action, label) in [
                (PillClickAction::OpenWidgets, "Widgets Board"),
                (PillClickAction::ToggleFlyout, "Quick View"),
                (PillClickAction::OpenDashboard, "Full Dashboard"),
            ] {
                if ui.selectable_label(app.config.pill.click_action == action, label).clicked() {
                    app.config.pill.click_action = action;
                    changed = true;
                }
            }
        });
        if app.config.pill.click_action == PillClickAction::OpenWidgets {
            ui.label(
                RichText::new("The Widgets board is the panel that the Weather button opens. On a PC without it, a click opens the quick view.")
                    .size(11.0)
                    .color(palette.text_secondary),
            );
        }

        if !app.monitors.is_empty() {
            ui.horizontal(|ui| {
                ui.label("Monitor:");
                for m in &app.monitors {
                    let lbl = if m.primary { format!("Display {} (Primary)", m.index + 1) } else { format!("Display {}", m.index + 1) };
                    if ui.selectable_label(app.config.pill.monitor_index == m.index, lbl).clicked() {
                        app.config.pill.monitor_index = m.index;
                        changed = true;
                    }
                }
            });
        }

        ui.add_space(6.0);
        changed |= ui.add(egui::Slider::new(&mut app.config.pill.width, 140..=520).text("Width (px)")).changed();
        changed |= ui.add(egui::Slider::new(&mut app.config.pill.height, 28..=46).text("Height (px)")).changed();
        changed |= ui.add(egui::Slider::new(&mut app.config.pill.corner_radius, 0.0..=22.0).text("Corner radius")).changed();
        changed |= ui.add(egui::Slider::new(&mut app.config.pill.bg_opacity, 0.0..=1.0).text("Background (0 = none, like Weather)")).changed();
        changed |= ui.add(egui::Slider::new(&mut app.config.pill.offset_x, -200..=600).text("X offset")).changed();
        changed |= ui.add(egui::Slider::new(&mut app.config.pill.offset_y, -20..=20).text("Y offset")).changed();
        if app.config.pill.anchor != PillAnchor::Floating {
            ui.label(
                RichText::new("The readings keep clear of Start, the Weather button and the tray. Where room is short there are fewer of them.")
                    .size(11.0)
                    .color(palette.text_secondary),
            );
        }
        changed |= ui.checkbox(&mut app.config.pill.show_border, "Show crisp border").changed();
    });

    ui.add_space(10.0);
    card_frame(palette).show(ui, |ui| {
        ui.label(RichText::new("Which Readings").size(14.0).strong());
        ui.add_space(6.0);
        let len = app.config.pill.metrics.len();
        let mut swap: Option<(usize, usize)> = None;
        for i in 0..len {
            let m = &mut app.config.pill.metrics[i];
            ui.horizontal(|ui| {
                changed |= ui.checkbox(&mut m.enabled, m.kind.label()).changed();
                changed |= ui.checkbox(&mut m.show_label, "Label").changed();
                for (st, lbl) in [
                    (PillMetricStyle::Sparkline, "Spark"),
                    (PillMetricStyle::Bars, "Bars"),
                    (PillMetricStyle::Ring, "Ring"),
                    (PillMetricStyle::Value, "Value"),
                ] {
                    if ui.selectable_label(m.style == st, lbl).clicked() {
                        m.style = st;
                        changed = true;
                    }
                }
                if i > 0 && ui.small_button("↑").clicked() {
                    swap = Some((i, i - 1));
                }
                if i + 1 < len && ui.small_button("↓").clicked() {
                    swap = Some((i, i + 1));
                }
            });
        }
        if let Some((a, b)) = swap {
            app.config.pill.metrics.swap(a, b);
            changed = true;
        }
    });

    ui.add_space(10.0);
    card_frame(palette).show(ui, |ui| {
        ui.label(RichText::new("Resource Mode").size(14.0).strong());
        ui.horizontal(|ui| {
            if ui.selectable_label(app.config.telemetry.resource_mode == ResourceMode::UltraLight, "Ultra-Light (Exit UI on close — ~8 MB idle)").clicked() {
                app.config.telemetry.resource_mode = ResourceMode::UltraLight;
                changed = true;
            }
            if ui.selectable_label(app.config.telemetry.resource_mode == ResourceMode::InstantFlyout, "Keep Quick View Warm").clicked() {
                app.config.telemetry.resource_mode = ResourceMode::InstantFlyout;
                changed = true;
            }
        });
    });

    changed
}

fn draw_theme_tab(app: &mut DashboardApp, ui: &mut egui::Ui, palette: &ResolvedPalette) -> bool {
    let mut changed = false;
    card_frame(palette).show(ui, |ui| {
        ui.label(RichText::new("Appearance").size(14.0).strong());
        ui.add_space(4.0);
        if let Some(s) = &app.latest {
            let sys = &s.system;
            let accent_hex = rgb_to_hex(sys.accent_rgb[0], sys.accent_rgb[1], sys.accent_rgb[2]);
            ui.label(
                RichText::new(format!(
                    "Windows 11 Detected: {} Apps · {} Taskbar · Accent {} · Transparency {}",
                    if sys.apps_light_theme { "Light" } else { "Dark" },
                    if sys.system_light_theme { "Light" } else { "Dark" },
                    accent_hex,
                    if sys.enable_transparency { "On" } else { "Off" },
                ))
                .size(11.5)
                .color(palette.accent),
            );
        }
        ui.add_space(4.0);
        changed |= ui.checkbox(&mut app.config.theme.sync_windows_accent, "Sync Windows 11 Accent Color").changed();
        changed |= ui.checkbox(&mut app.config.theme.flyout_follow_apps_theme, "Quick view follows Apps theme (instead of Taskbar/Shell)").changed();
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Theme mode:");
            for (m, lbl) in [
                (ThemeMode::Auto, "Auto (Windows sync)"),
                (ThemeMode::Light, "Light"),
                (ThemeMode::Dark, "Dark"),
                (ThemeMode::Custom, "Custom"),
            ] {
                if ui.selectable_label(app.config.theme.mode == m, lbl).clicked() {
                    app.config.theme.mode = m;
                    changed = true;
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label("Surface:");
            for (s, lbl) in [
                (SurfaceStyle::FluentGlass, "Fluent Glass"),
                (SurfaceStyle::SolidCrisp, "Solid Crisp"),
                (SurfaceStyle::HighContrast, "High Contrast"),
            ] {
                if ui.selectable_label(app.config.theme.surface_style == s, lbl).clicked() {
                    app.config.theme.surface_style = s;
                    changed = true;
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label("Font:");
            for (f, lbl) in [
                (FontChoice::SegoeUI, "Segoe UI Variable"),
                (FontChoice::Consolas, "Consolas (Mono)"),
                (FontChoice::Compact, "Compact"),
            ] {
                if ui.selectable_label(app.config.theme.font_family == f, lbl).clicked() {
                    app.config.theme.font_family = f;
                    changed = true;
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label("Density:");
            for (d, lbl) in [
                (DensityMode::Compact, "Compact"),
                (DensityMode::Comfortable, "Comfortable"),
                (DensityMode::Spacious, "Spacious"),
            ] {
                if ui.selectable_label(app.config.theme.density == d, lbl).clicked() {
                    app.config.theme.density = d;
                    changed = true;
                }
            }
        });
        changed |= ui.add(egui::Slider::new(&mut app.config.theme.ui_scale, 0.85..=1.20).text("UI Scale")).changed();
    });

    ui.add_space(10.0);
    card_frame(palette).show(ui, |ui| {
        ui.label(RichText::new("Per-Subsystem Accent Colors").size(14.0).strong());
        ui.add_space(6.0);
        egui::Grid::new("color_pickers").num_columns(4).spacing([20.0, 8.0]).show(ui, |ui| {
            changed |= color_row(ui, "CPU", &mut app.config.theme.colors.cpu);
            changed |= color_row(ui, "CPU Kernel", &mut app.config.theme.colors.cpu_kernel);
            ui.end_row();
            changed |= color_row(ui, "Memory", &mut app.config.theme.colors.memory);
            changed |= color_row(ui, "Disk", &mut app.config.theme.colors.disk);
            ui.end_row();
            changed |= color_row(ui, "Net Receive", &mut app.config.theme.colors.net_recv);
            changed |= color_row(ui, "Net Send", &mut app.config.theme.colors.net_send);
            ui.end_row();
            changed |= color_row(ui, "GPU", &mut app.config.theme.colors.gpu);
            changed |= color_row(ui, "GPU Temp", &mut app.config.theme.colors.gpu_temp);
            ui.end_row();
            changed |= color_row(ui, "VRAM", &mut app.config.theme.colors.vram);
            changed |= color_row(ui, "UI Accent", &mut app.config.theme.colors.accent);
            ui.end_row();
        });
    });

    changed
}

fn color_row(ui: &mut egui::Ui, label: &str, hex: &mut String) -> bool {
    let (mut r, mut g, mut b) = parse_hex_rgb(hex);
    let mut rgb = [r, g, b];
    ui.label(label);
    let ch = ui.color_edit_button_srgb(&mut rgb).changed();
    if ch {
        r = rgb[0];
        g = rgb[1];
        b = rgb[2];
        *hex = rgb_to_hex(r, g, b);
    }
    ch
}

fn draw_charts_tab(app: &mut DashboardApp, ui: &mut egui::Ui, palette: &ResolvedPalette) -> bool {
    let mut changed = false;
    card_frame(palette).show(ui, |ui| {
        ui.label(RichText::new("Chart Appearance").size(14.0).strong());
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Chart style:");
            for (st, lbl) in [
                (ChartStyle::Area, "Area"),
                (ChartStyle::Spline, "Spline"),
                (ChartStyle::Line, "Line"),
                (ChartStyle::Step, "Step"),
                (ChartStyle::Bars, "Bars"),
            ] {
                if ui.selectable_label(app.config.charts.style == st, lbl).clicked() {
                    app.config.charts.style = st;
                    changed = true;
                }
            }
        });
        changed |= ui.add(egui::Slider::new(&mut app.config.charts.line_width, 0.8..=3.2).text("Line width")).changed();
        changed |= ui.add(egui::Slider::new(&mut app.config.charts.fill_opacity, 0.05..=0.50).text("Fill opacity")).changed();
        changed |= ui.add(egui::Slider::new(&mut app.config.charts.grid_density, 2..=8).text("Gridlines")).changed();
        changed |= ui.checkbox(&mut app.config.charts.show_gridlines, "Show gridlines").changed();
        changed |= ui.checkbox(&mut app.config.charts.show_axis_labels, "Show axis labels").changed();
        changed |= ui.checkbox(&mut app.config.charts.show_thresholds, "Show alert threshold lines").changed();
        changed |= ui.checkbox(&mut app.config.charts.sync_crosshair, "Synchronized crosshair across all cores").changed();
        changed |= ui.checkbox(&mut app.config.charts.show_stats_badges, "Show Min / Avg / Max / P95 badges").changed();
        changed |= ui.checkbox(&mut app.config.charts.show_kernel_times, "Show CPU kernel times by default").changed();

        ui.horizontal(|ui| {
            ui.label("Default CPU view:");
            for (v, lbl) in [
                (CpuViewMode::LogicalGrid, "Logical Grid"),
                (CpuViewMode::Overall, "Overall"),
                (CpuViewMode::Bars, "Bars"),
                (CpuViewMode::Heatmap, "Heatmap"),
            ] {
                if ui.selectable_label(app.config.charts.cpu_default_view == v, lbl).clicked() {
                    app.config.charts.cpu_default_view = v;
                    app.cpu_view_mode = v;
                    changed = true;
                }
            }
        });
    });

    ui.add_space(10.0);
    card_frame(palette).show(ui, |ui| {
        ui.label(RichText::new("Telemetry & Units").size(14.0).strong());
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Polling rate:");
            for ms in [500u32, 1000, 2000, 5000] {
                if ui.selectable_label(app.config.telemetry.poll_interval_ms == ms, format!("{}ms", ms)).clicked() {
                    app.config.telemetry.poll_interval_ms = ms;
                    changed = true;
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label("History retention:");
            for d in [1u32, 3, 7] {
                if ui.selectable_label(app.config.telemetry.retention_days == d, format!("{} day(s)", d)).clicked() {
                    app.config.telemetry.retention_days = d;
                    changed = true;
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label("Temperature unit:");
            if ui.selectable_label(app.config.telemetry.temp_unit == TempUnit::Celsius, "°C").clicked() {
                app.config.telemetry.temp_unit = TempUnit::Celsius;
                changed = true;
            }
            if ui.selectable_label(app.config.telemetry.temp_unit == TempUnit::Fahrenheit, "°F").clicked() {
                app.config.telemetry.temp_unit = TempUnit::Fahrenheit;
                changed = true;
            }
        });
        ui.horizontal(|ui| {
            ui.label("Network unit:");
            for (u, lbl) in [
                (NetUnit::AutoBits, "Auto bps"),
                (NetUnit::AutoBytes, "Auto B/s"),
                (NetUnit::Mbps, "Mbps"),
                (NetUnit::MBps, "MB/s"),
            ] {
                if ui.selectable_label(app.config.telemetry.net_unit == u, lbl).clicked() {
                    app.config.telemetry.net_unit = u;
                    changed = true;
                }
            }
        });
        ui.add_space(4.0);
        changed |= ui
            .checkbox(
                &mut app.config.telemetry.always_on_nvml,
                "Always-on NVIDIA NVML in the background (exact Watts/throttling, +~19 MB RAM)",
            )
            .changed();
    });

    changed
}

fn draw_layout_tab(app: &mut DashboardApp, ui: &mut egui::Ui, palette: &ResolvedPalette) -> bool {
    let mut changed = false;
    card_frame(palette).show(ui, |ui| {
        ui.label(RichText::new("Quick View Size & Cards").size(14.0).strong());
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Quick view size:");
            for (sz, lbl) in [
                (FlyoutSize::Compact, "Compact (420×520)"),
                (FlyoutSize::Standard, "Standard (480×620)"),
                (FlyoutSize::Large, "Large (560×700)"),
            ] {
                if ui.selectable_label(app.config.flyout.size == sz, lbl).clicked() {
                    app.config.flyout.size = sz;
                    changed = true;
                }
            }
        });
        ui.add_space(4.0);
        let len = app.config.flyout.cards.len();
        let mut swap: Option<(usize, usize)> = None;
        for i in 0..len {
            let c = &mut app.config.flyout.cards[i];
            ui.horizontal(|ui| {
                changed |= ui.checkbox(&mut c.enabled, c.kind.label()).changed();
                if i > 0 && ui.small_button("↑").clicked() {
                    swap = Some((i, i - 1));
                }
                if i + 1 < len && ui.small_button("↓").clicked() {
                    swap = Some((i, i + 1));
                }
            });
        }
        if let Some((a, b)) = swap {
            app.config.flyout.cards.swap(a, b);
            changed = true;
        }
    });

    ui.add_space(10.0);
    card_frame(palette).show(ui, |ui| {
        ui.label(RichText::new("Sidebar Visibility").size(14.0).strong());
        ui.add_space(4.0);
        for (key, lbl) in [
            ("overview", "Overview"),
            ("cpu", "CPU"),
            ("memory", "Memory"),
            ("disks", "Disks"),
            ("network", "Network"),
            ("gpus", "GPUs"),
            ("sensors", "Sensors & Firmware"),
            ("history", "History & Compare"),
            ("processes", "Processes"),
        ] {
            let mut visible = !app.config.dashboard.sidebar_hidden.contains(&key.to_string());
            if ui.checkbox(&mut visible, lbl).changed() {
                if visible {
                    app.config.dashboard.sidebar_hidden.retain(|x| x != key);
                } else {
                    app.config.dashboard.sidebar_hidden.push(key.to_string());
                }
                changed = true;
            }
        }
    });

    changed
}

fn draw_alerts_tab(app: &mut DashboardApp, ui: &mut egui::Ui, palette: &ResolvedPalette) -> bool {
    let mut changed = false;
    card_frame(palette).show(ui, |ui| {
        ui.label(RichText::new("Alert & Spike Thresholds").size(14.0).strong());
        ui.add_space(6.0);
        changed |= ui.checkbox(&mut app.config.alerts.pill_flash_on_alert, "Highlight the readings on the taskbar on alert").changed();
        changed |= ui.checkbox(&mut app.config.alerts.show_spike_markers, "Show spike markers on history charts").changed();
        ui.add_space(8.0);

        changed |= rule_editor(ui, "CPU Utilization (%)", &mut app.config.alerts.cpu_pct, 100.0);
        changed |= rule_editor(ui, "Memory Usage (%)", &mut app.config.alerts.mem_pct, 100.0);
        changed |= rule_editor(ui, "GPU Utilization (%)", &mut app.config.alerts.gpu_pct, 100.0);
        changed |= rule_editor(ui, "GPU Temperature (°C)", &mut app.config.alerts.gpu_temp_c, 105.0);
        changed |= rule_editor(ui, "Disk Active Time (%)", &mut app.config.alerts.disk_pct, 100.0);
    });
    changed
}

fn rule_editor(ui: &mut egui::Ui, label: &str, rule: &mut crate::config::AlertRule, max: f32) -> bool {
    let mut ch = false;
    ui.horizontal(|ui| {
        ch |= ui.checkbox(&mut rule.enabled, label).changed();
        ui.add_enabled_ui(rule.enabled, |ui| {
            ch |= ui.add(egui::Slider::new(&mut rule.warning, 10.0..=max).text("Warn")).changed();
            ch |= ui.add(egui::Slider::new(&mut rule.critical, 15.0..=max).text("Crit")).changed();
        });
    });
    ch
}

/// How to add the widget to the Widgets board, which only the user can do.
pub fn draw_widget_tip(ui: &mut egui::Ui, palette: &ResolvedPalette) {
    ui.vertical(|ui| {
        ui.label(RichText::new("Add Performance to the Windows Widgets board").size(13.0).strong());
        // The service behind the board can miss an app that was installed while it was running.
        ui.label(
            RichText::new("In the board, choose Add widgets (+), then Performance. Not listed? Sign out of Windows and back in once.")
                .size(11.5)
                .color(palette.text_secondary),
        );
    });
    if ui.button("Open Widgets Board").clicked() {
        crate::telemetry::system_state::open_uri("ms-widgetboard:");
    }
}

fn draw_about_tab(app: &mut DashboardApp, ui: &mut egui::Ui, palette: &ResolvedPalette) {
    let is_store = crate::telemetry::system_state::is_msix_packaged();
    card_frame(palette).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Performance").size(20.0).strong());
            ui.label(RichText::new(format!("v{}", env!("CARGO_PKG_VERSION"))).size(13.0).color(palette.text_secondary));
            egui::Frame::none()
                .fill(with_alpha(palette.accent, 0.16))
                .stroke(egui::Stroke::new(1.0_f32, with_alpha(palette.accent, 0.55)))
                .rounding(egui::Rounding::same(4.0))
                .inner_margin(egui::Margin::symmetric(6.0, 2.0))
                .show(ui, |ui| {
                    let badge = if is_store { "Microsoft Store (MSIX)" } else { "Local Build" };
                    ui.label(RichText::new(badge).size(10.5).color(palette.accent));
                });
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new("Ultra-lightweight pure native Rust Windows 11 taskbar performance widget & historical telemetry studio.")
                .size(12.0)
                .color(palette.text_secondary),
        );
        ui.label(RichText::new("Copyright © 2026 Kabron Kline  ·  MIT License (Open Source)").size(11.5));
        ui.add_space(10.0);

        ui.horizontal_wrapped(|ui| {
            if ui.button("Open GitHub Repo ↗").clicked() {
                crate::telemetry::system_state::open_uri("https://github.com/kabronkline/winperfwidget");
            }
            if ui.button("Report Issue ↗").clicked() {
                crate::telemetry::system_state::open_uri("https://github.com/kabronkline/winperfwidget/issues");
            }
            if ui.button("Privacy Policy ↗").clicked() {
                crate::telemetry::system_state::open_uri("https://github.com/kabronkline/winperfwidget/blob/main/PRIVACY.md");
            }
            if ui.button("Open Local Data Folder").clicked() {
                let dir = crate::config::app_data_dir();
                let _ = std::fs::create_dir_all(&dir);
                crate::telemetry::system_state::open_uri(&dir.to_string_lossy());
            }
        });
    });

    if app.has_board_widget {
        ui.add_space(10.0);
        card_frame(palette).show(ui, |ui| ui.horizontal(|ui| draw_widget_tip(ui, palette)));
    }

    ui.add_space(10.0);
    card_frame(palette).show(ui, |ui| {
        ui.label(RichText::new("Privacy & Architecture").size(14.0).strong().color(palette.disk));
        ui.add_space(4.0);
        ui.label(RichText::new("• 100% Local & Private: Zero telemetry, zero analytics, zero ads, and zero outbound network requests.").size(11.5));
        ui.label(RichText::new("• All configuration and 7-day history stay exclusively on your PC in %LOCALAPPDATA%\\WinPerfWidget.").size(11.5));
        ui.label(RichText::new("• Pure native Rust binary with statically linked CRT and zero kernel drivers installed.").size(11.5));
    });

    ui.add_space(10.0);
    card_frame(palette).show(ui, |ui| {
        ui.label(RichText::new("Keyboard Shortcuts").size(14.0).strong());
        ui.add_space(6.0);
        egui::Grid::new("shortcuts_grid").num_columns(2).spacing([28.0, 4.0]).show(ui, |ui| {
            for (k, desc) in [
                ("Space", "Pause / Resume live telemetry"),
                ("Ctrl + 1..9", "Jump to Overview, CPU, Memory, Disk, Network, GPU, Sensors, History, Processes"),
                ("Ctrl + ,", "Open Customize Studio"),
                ("Ctrl + E", "Export active history window as CSV"),
                ("F1", "Open About & Privacy"),
                ("Esc (Quick View)", "Close it unless it is kept open"),
                ("Drag / Dbl-Click", "Brush-zoom any chart / reset zoom"),
            ] {
                ui.label(RichText::new(k).size(11.5).monospace().strong().color(palette.accent));
                ui.label(RichText::new(desc).size(11.5));
                ui.end_row();
            }
        });
    });
}
