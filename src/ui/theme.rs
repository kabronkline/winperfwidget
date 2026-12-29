use crate::config::{find_preset, parse_hex_rgb, AppConfig, FontChoice, SurfaceStyle, ThemeMode};
use crate::model::SystemStateSample;
use egui::{Color32, FontData, FontDefinitions, FontFamily, Rounding, Stroke, Visuals};
use std::fs;
use std::os::windows::io::AsRawHandle;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Memory::{CreateFileMappingW, MapViewOfFile, FILE_MAP_READ, PAGE_READONLY};

#[derive(Debug, Clone, Copy)]
pub struct ResolvedPalette {
    pub is_dark: bool,
    pub bg_app: Color32,
    pub bg_surface: Color32,
    pub bg_elevated: Color32,
    pub border: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub cpu: Color32,
    pub cpu_kernel: Color32,
    pub memory: Color32,
    pub disk: Color32,
    pub net_recv: Color32,
    pub net_send: Color32,
    pub gpu: Color32,
    pub gpu_temp: Color32,
    pub vram: Color32,
    pub accent: Color32,
    pub warn: Color32,
    pub crit: Color32,
}

fn hex_c(hex: &str) -> Color32 {
    let (r, g, b) = parse_hex_rgb(hex);
    Color32::from_rgb(r, g, b)
}

pub fn with_alpha(c: Color32, a: f32) -> Color32 {
    let alpha = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}

impl ResolvedPalette {
    /// Resolves effective palette from user config + live Windows 11 Personalization/DWM state.
    /// `follow_apps_theme`: `true` for full Dashboard window (matches `AppsUseLightTheme`),
    /// `false` for Taskbar Pill / Flyout (matches `SystemUsesLightTheme` like Win11 Widgets).
    pub fn from_config(cfg: &AppConfig, sys: &SystemStateSample, follow_apps_theme: bool) -> Self {
        let preset = find_preset(&cfg.theme.preset_id);
        let is_dark = match cfg.theme.mode {
            ThemeMode::Auto => {
                if follow_apps_theme {
                    !sys.apps_light_theme
                } else {
                    !sys.system_light_theme
                }
            }
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
            ThemeMode::Custom => preset.is_dark,
        };

        // Pick base surfaces matching is_dark (if Auto flips dark/light against preset, pick matching Fluent base)
        let base_preset = if is_dark == preset.is_dark {
            preset
        } else if is_dark {
            find_preset("win11-dark")
        } else {
            find_preset("win11-light")
        };

        let (bg_app, bg_surface, bg_elevated, border) = match cfg.theme.surface_style {
            SurfaceStyle::HighContrast => {
                if is_dark {
                    (Color32::BLACK, Color32::from_rgb(10, 10, 12), Color32::from_rgb(20, 20, 26), Color32::from_rgb(140, 140, 155))
                } else {
                    (Color32::WHITE, Color32::WHITE, Color32::from_rgb(245, 245, 248), Color32::from_rgb(40, 40, 48))
                }
            }
            _ => (
                hex_c(base_preset.bg_app),
                hex_c(base_preset.bg_surface),
                hex_c(base_preset.bg_elevated),
                hex_c(base_preset.border),
            ),
        };

        let use_custom = cfg.theme.mode == ThemeMode::Custom || is_dark == preset.is_dark;
        let pick = |custom: &str, def: &str| {
            if use_custom { hex_c(custom) } else { hex_c(def) }
        };

        let accent = if cfg.theme.sync_windows_accent && cfg.theme.mode == ThemeMode::Auto {
            let rgb = if is_dark { sys.accent_light_rgb } else { sys.accent_rgb };
            Color32::from_rgb(rgb[0], rgb[1], rgb[2])
        } else {
            pick(&cfg.theme.colors.accent, base_preset.accent)
        };

        Self {
            is_dark,
            bg_app,
            bg_surface,
            bg_elevated,
            border,
            text_primary: hex_c(base_preset.text_primary),
            text_secondary: hex_c(base_preset.text_secondary),
            cpu: pick(&cfg.theme.colors.cpu, base_preset.cpu),
            cpu_kernel: pick(&cfg.theme.colors.cpu_kernel, base_preset.cpu_kernel),
            memory: pick(&cfg.theme.colors.memory, base_preset.memory),
            disk: pick(&cfg.theme.colors.disk, base_preset.disk),
            net_recv: pick(&cfg.theme.colors.net_recv, base_preset.net_recv),
            net_send: pick(&cfg.theme.colors.net_send, base_preset.net_send),
            gpu: pick(&cfg.theme.colors.gpu, base_preset.gpu),
            gpu_temp: pick(&cfg.theme.colors.gpu_temp, base_preset.gpu_temp),
            vram: pick(&cfg.theme.colors.vram, base_preset.vram),
            accent,
            warn: if is_dark { Color32::from_rgb(251, 191, 36) } else { Color32::from_rgb(217, 119, 6) },
            crit: if is_dark { Color32::from_rgb(248, 113, 113) } else { Color32::from_rgb(220, 38, 38) },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_windows_11_auto_theme_sync() {
        let mut cfg = AppConfig::default();
        cfg.theme.mode = ThemeMode::Auto;
        cfg.theme.sync_windows_accent = true;
        let sys = SystemStateSample {
            system_light_theme: false,
            apps_light_theme: true,
            accent_rgb: [78, 120, 156],
            accent_light_rgb: [97, 143, 176],
            ..Default::default()
        };

        // Dashboard follows AppsUseLightTheme=1 -> Light + Windows Base Accent #4E789C
        let dash = ResolvedPalette::from_config(&cfg, &sys, true);
        assert!(!dash.is_dark);
        assert_eq!(dash.accent, Color32::from_rgb(78, 120, 156));

        // Pill/Flyout follows SystemUsesLightTheme=0 -> Dark + Windows Light1 Accent #618FB0
        let shell = ResolvedPalette::from_config(&cfg, &sys, false);
        assert!(shell.is_dark);
        assert_eq!(shell.accent, Color32::from_rgb(97, 143, 176));
    }

    #[test]
    fn test_fonts_have_every_symbol_of_the_ui() {
        let ui = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui");
        let mut symbols = std::collections::BTreeSet::new();
        for dir in [ui.clone(), ui.join("views")] {
            for file in fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).filter(|f| f.is_file()) {
                symbols.extend(fs::read_to_string(file).unwrap().chars().filter(|c| !c.is_ascii()));
            }
        }
        assert!(symbols.contains(&'▦'));
        for choice in [FontChoice::SegoeUI, FontChoice::Consolas] {
            let fonts = egui::epaint::Fonts::new(1.0, 2048, windows_fonts(choice));
            let missing: Vec<_> = symbols.iter().filter(|c| !fonts.has_glyph(&egui::FontId::proportional(14.0), **c)).collect();
            assert!(missing.is_empty(), "{choice:?} lacks {missing:?}");
        }
    }
}

pub fn load_windows_fonts(ctx: &egui::Context, choice: FontChoice) {
    ctx.set_fonts(windows_fonts(choice));
}

fn windows_fonts(choice: FontChoice) -> FontDefinitions {
    let mut fonts = FontDefinitions::default();

    let candidates: &[&str] = match choice {
        FontChoice::Consolas => &[r"C:\Windows\Fonts\consola.ttf", r"C:\Windows\Fonts\segoeui.ttf"],
        FontChoice::SegoeUI | FontChoice::Compact => &[
            r"C:\Windows\Fonts\SegUIVar.ttf",
            r"C:\Windows\Fonts\segoeui.ttf",
            r"C:\Windows\Fonts\arial.ttf",
        ],
    };

    for path in candidates {
        if let Some(bytes) = map_file(path) {
            fonts
                .font_data
                .insert("win_primary".to_owned(), FontData::from_static(bytes));
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "win_primary".to_owned());
            if choice == FontChoice::Consolas {
                fonts
                    .families
                    .entry(FontFamily::Monospace)
                    .or_default()
                    .insert(0, "win_primary".to_owned());
            }
            break;
        }
    }

    if let Some(bytes) = map_file(r"C:\Windows\Fonts\consola.ttf") {
        fonts
            .font_data
            .insert("win_mono".to_owned(), FontData::from_static(bytes));
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "win_mono".to_owned());
    }

    // egui's own monospace font is part of the program and has symbols that the others lack, such as
    // those in the sidebar. They are small there, so this makes them as large as the other symbols.
    if let Some(mut symbols) = fonts.font_data.get("Hack").cloned() {
        symbols.tweak.scale = 1.35;
        fonts.font_data.insert("symbols".to_owned(), symbols);
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .push("symbols".to_owned());
    }

    fonts
}

pub fn apply_theme(ctx: &egui::Context, cfg: &AppConfig, palette: &ResolvedPalette) {
    let mut v = if palette.is_dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    v.panel_fill = palette.bg_app;
    v.window_fill = palette.bg_surface;
    v.faint_bg_color = palette.bg_elevated;
    v.extreme_bg_color = palette.bg_surface;
    v.override_text_color = Some(palette.text_primary);
    v.window_stroke = Stroke::new(1.0_f32, palette.border);
    v.window_rounding = Rounding::same(8.0);

    v.widgets.noninteractive.bg_fill = palette.bg_surface;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, palette.border);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, palette.text_primary);
    v.widgets.noninteractive.rounding = Rounding::same(6.0);

    v.widgets.inactive.bg_fill = palette.bg_elevated;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, palette.border);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, palette.text_primary);
    v.widgets.inactive.rounding = Rounding::same(6.0);

    v.widgets.hovered.bg_fill = with_alpha(palette.accent, if palette.is_dark { 0.22 } else { 0.12 });
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, palette.accent);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, palette.text_primary);
    v.widgets.hovered.rounding = Rounding::same(6.0);

    v.widgets.active.bg_fill = with_alpha(palette.accent, if palette.is_dark { 0.34 } else { 0.20 });
    v.widgets.active.bg_stroke = Stroke::new(1.2_f32, palette.accent);
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, palette.text_primary);
    v.widgets.active.rounding = Rounding::same(6.0);

    v.selection.bg_fill = with_alpha(palette.accent, 0.28);
    v.selection.stroke = Stroke::new(1.0_f32, palette.accent);

    ctx.set_visuals(v);
    ctx.set_pixels_per_point(ctx.pixels_per_point().max(1.0));
    let zoom = cfg.theme.ui_scale.clamp(0.85, 1.25);
    ctx.set_zoom_factor(zoom);
}

pub fn card_frame(palette: &ResolvedPalette) -> egui::Frame {
    egui::Frame::none()
        .fill(palette.bg_surface)
        .stroke(Stroke::new(1.0_f32, palette.border))
        .rounding(Rounding::same(8.0))
        .inner_margin(egui::Margin::same(12.0))
}

/// Makes a file readable for as long as the program runs. Windows reads only the parts that are used, and
/// shares them with other programs, where a copy would be the program's own memory.
fn map_file(path: &str) -> Option<&'static [u8]> {
    let file = fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len() as usize;
    unsafe {
        let mapping = CreateFileMappingW(HANDLE(file.as_raw_handle()), None, PAGE_READONLY, 0, 0, None).ok()?;
        let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
        let _ = CloseHandle(mapping);
        (!view.Value.is_null()).then(|| std::slice::from_raw_parts(view.Value as *const u8, len))
    }
}
