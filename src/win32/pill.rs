use crate::config::{
    find_preset, parse_hex_rgb, AppConfig, PillAnchor, PillMetricKind, PillMetricStyle, ThemeMode,
};
use crate::format::{format_net_compact, format_temp};
use crate::model::{MonitorInfo, TelemetrySample};
use crate::win32::dwm::taskbar_rect_for_monitor;
use std::collections::VecDeque;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
    D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1PathGeometry, ID2D1RenderTarget,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_ROUNDED_RECT,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::core::Interface;
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP,
    HDC,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, GetWindowRect, SetWindowPos, ShowWindow, UpdateLayeredWindow,
    HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE,
    ULW_ALPHA, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

fn c_rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: a.clamp(0.0, 1.0),
    }
}

fn c_hex(hex: &str, a: f32) -> D2D1_COLOR_F {
    let (r, g, b) = parse_hex_rgb(hex);
    c_rgba(r, g, b, a)
}

pub struct PillWindow {
    pub hwnd: HWND,
    d2d_factory: ID2D1Factory,
    dwrite_factory: IDWriteFactory,
    render_target: ID2D1DCRenderTarget,
    font_value: IDWriteTextFormat,
    font_label: IDWriteTextFormat,
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_obj: windows::Win32::Graphics::Gdi::HGDIOBJ,
    dib_w: i32,
    dib_h: i32,
    pub cpu_hist: VecDeque<f32>,
    pub gpu_hist: VecDeque<f32>,
    pub mem_hist: VecDeque<f32>,
    pub disk_hist: VecDeque<f32>,
    pub hovered: bool,
    pub visible: bool,
    pub last_rect: (i32, i32, i32, i32),
}

impl PillWindow {
    pub fn new(class_name: *const u16) -> Option<Self> {
        unsafe {
            let ex_style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
            let hwnd = CreateWindowExW(
                ex_style,
                windows::core::PCWSTR(class_name),
                w!("WinPerfWidget Pill"),
                WS_POPUP,
                10,
                10,
                316,
                36,
                HWND::default(),
                None,
                None,
                None,
            )
            .ok()?;

            let d2d_factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()?;
            let dwrite_factory: IDWriteFactory =
                DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;

            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            let render_target = d2d_factory.CreateDCRenderTarget(&rt_props).ok()?;
            render_target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            render_target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

            let font_value = dwrite_factory
                .CreateTextFormat(
                    w!("Segoe UI Variable Text"),
                    None,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    12.5,
                    w!("en-US"),
                )
                .or_else(|_| {
                    dwrite_factory.CreateTextFormat(
                        w!("Segoe UI"),
                        None,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        12.5,
                        w!("en-US"),
                    )
                })
                .ok()?;
            let _ = font_value.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            let _ = font_value.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);

            let font_label = dwrite_factory
                .CreateTextFormat(
                    w!("Segoe UI Variable Text"),
                    None,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    9.5,
                    w!("en-US"),
                )
                .or_else(|_| {
                    dwrite_factory.CreateTextFormat(
                        w!("Segoe UI"),
                        None,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        9.5,
                        w!("en-US"),
                    )
                })
                .ok()?;
            let _ = font_label.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            let _ = font_label.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);

            let mem_dc = CreateCompatibleDC(HDC::default());
            let mut pill = Self {
                hwnd,
                d2d_factory,
                dwrite_factory,
                render_target,
                font_value,
                font_label,
                mem_dc,
                bitmap: HBITMAP::default(),
                old_obj: windows::Win32::Graphics::Gdi::HGDIOBJ::default(),
                dib_w: 0,
                dib_h: 0,
                cpu_hist: VecDeque::with_capacity(32),
                gpu_hist: VecDeque::with_capacity(32),
                mem_hist: VecDeque::with_capacity(32),
                disk_hist: VecDeque::with_capacity(32),
                hovered: false,
                visible: true,
                last_rect: (0, 0, 316, 36),
            };
            pill.ensure_dib(316, 36);
            Some(pill)
        }
    }

    fn ensure_dib(&mut self, w: i32, h: i32) {
        let w = w.max(60);
        let h = h.max(24);
        if self.dib_w == w && self.dib_h == h && !self.bitmap.0.is_null() {
            return;
        }
        unsafe {
            if !self.old_obj.0.is_null() {
                SelectObject(self.mem_dc, self.old_obj);
                self.old_obj = windows::Win32::Graphics::Gdi::HGDIOBJ::default();
            }
            if !self.bitmap.0.is_null() {
                let _ = DeleteObject(self.bitmap);
                self.bitmap = HBITMAP::default();
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            if let Ok(hbmp) = CreateDIBSection(self.mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
                self.old_obj = SelectObject(self.mem_dc, hbmp);
                self.bitmap = hbmp;
                self.dib_w = w;
                self.dib_h = h;
            }
        }
    }

    pub fn push_sample(&mut self, sample: &TelemetrySample) {
        let push = |q: &mut VecDeque<f32>, v: f32| {
            q.push_back(v.clamp(0.0, 100.0));
            while q.len() > 24 {
                q.pop_front();
            }
        };
        push(&mut self.cpu_hist, sample.cpu.total_pct);
        push(
            &mut self.gpu_hist,
            sample.gpus.first().map(|g| g.util_pct).unwrap_or(0.0),
        );
        push(&mut self.mem_hist, sample.memory.used_pct);
        let max_disk = sample
            .disks
            .iter()
            .map(|d| d.active_pct)
            .fold(0.0f32, f32::max);
        push(&mut self.disk_hist, max_disk);
    }

    pub fn compute_rect(&self, cfg: &AppConfig, monitors: &[MonitorInfo]) -> (i32, i32, i32, i32) {
        let mon = monitors
            .get(cfg.pill.monitor_index)
            .or_else(|| monitors.first());
        let Some(mon) = mon else {
            return (16, 1000, 16 + cfg.pill.width, 1000 + cfg.pill.height);
        };
        let scale = mon.dpi as f32 / 96.0;
        let w = ((cfg.pill.width as f32) * scale).round() as i32;
        let h = ((cfg.pill.height as f32) * scale).round() as i32;
        let (tl, tt, tr, tb) = taskbar_rect_for_monitor(mon);
        let tb_h = tb - tt;

        if cfg.pill.anchor == PillAnchor::Floating {
            let x = cfg.pill.floating_x.clamp(mon.x, (mon.x + mon.width - w).max(mon.x));
            let y = cfg.pill.floating_y.clamp(mon.y, (mon.y + mon.height - h).max(mon.y));
            return (x, y, x + w, y + h);
        }

        let y = tt + (tb_h - h) / 2 + cfg.pill.offset_y;
        let x = match cfg.pill.anchor {
            PillAnchor::Left => tl + cfg.pill.offset_x,
            PillAnchor::CenterLeft => tl + ((tr - tl) / 4) - w / 2 + cfg.pill.offset_x,
            PillAnchor::Right => tr - w - (235.0 * scale) as i32 - cfg.pill.offset_x,
            PillAnchor::Floating => cfg.pill.floating_x,
        };
        let x = x.clamp(mon.x, (mon.x + mon.width - w).max(mon.x));
        (x, y, x + w, y + h)
    }

    pub fn set_visible(&mut self, show: bool) {
        if self.visible == show {
            return;
        }
        self.visible = show;
        unsafe {
            let _ = ShowWindow(self.hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
            if show {
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
            }
        }
    }

    pub fn keep_on_top(&self) {
        if !self.visible {
            return;
        }
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            );
        }
    }

    pub fn current_rect(&self) -> (i32, i32, i32, i32) {
        unsafe {
            let mut r = RECT::default();
            if GetWindowRect(self.hwnd, &mut r).is_ok() {
                (r.left, r.top, r.right, r.bottom)
            } else {
                self.last_rect
            }
        }
    }

    pub fn render(
        &mut self,
        cfg: &AppConfig,
        sample: Option<&TelemetrySample>,
        monitors: &[MonitorInfo],
    ) {
        let (x, y, right, bottom) = self.compute_rect(cfg, monitors);
        let w = (right - x).max(60);
        let h = (bottom - y).max(24);
        self.last_rect = (x, y, right, bottom);
        self.ensure_dib(w, h);

        let scale = monitors
            .get(cfg.pill.monitor_index)
            .or_else(|| monitors.first())
            .map(|m| m.dpi as f32 / 96.0)
            .unwrap_or(1.0);

        let default_sys = crate::model::SystemStateSample::default();
        let sys = sample.map(|s| &s.system).unwrap_or(&default_sys);
        let is_dark = match cfg.theme.mode {
            ThemeMode::Auto => !sys.system_light_theme,
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
            ThemeMode::Custom => find_preset(&cfg.theme.preset_id).is_dark,
        };
        let eff_opacity = if sys.enable_transparency {
            cfg.pill.bg_opacity
        } else {
            1.0
        };
        let win_accent = if is_dark { sys.accent_light_rgb } else { sys.accent_rgb };

        // Check alert state
        let mut is_warn = false;
        let mut is_crit = false;
        if cfg.alerts.pill_flash_on_alert {
            if let Some(s) = sample {
                let check = |v: f32, r: &crate::config::AlertRule, w: &mut bool, c: &mut bool| {
                    if !r.enabled {
                        return;
                    }
                    if v >= r.critical {
                        *c = true;
                    } else if v >= r.warning {
                        *w = true;
                    }
                };
                check(s.cpu.total_pct, &cfg.alerts.cpu_pct, &mut is_warn, &mut is_crit);
                check(s.memory.used_pct, &cfg.alerts.mem_pct, &mut is_warn, &mut is_crit);
                if let Some(g) = s.gpus.first() {
                    check(g.util_pct, &cfg.alerts.gpu_pct, &mut is_warn, &mut is_crit);
                    if let Some(t) = g.temp_c {
                        check(t, &cfg.alerts.gpu_temp_c, &mut is_warn, &mut is_crit);
                    }
                }
            }
        }

        let (bg, border, text_primary, text_secondary) = if is_dark {
            let alpha = if self.hovered {
                (eff_opacity + 0.14).min(0.98)
            } else {
                eff_opacity
            };
            let bg = if is_crit {
                c_rgba(92, 24, 34, alpha)
            } else if is_warn {
                c_rgba(92, 58, 16, alpha)
            } else if sys.shell_color_prevalence && cfg.theme.sync_windows_accent {
                c_rgba(win_accent[0] / 3, win_accent[1] / 3, win_accent[2] / 3, alpha)
            } else if self.hovered {
                c_rgba(46, 46, 52, alpha)
            } else {
                c_rgba(28, 28, 32, alpha)
            };
            let border = if is_crit {
                c_rgba(248, 113, 113, 0.85)
            } else if is_warn {
                c_rgba(251, 191, 36, 0.78)
            } else if self.hovered && cfg.theme.sync_windows_accent {
                c_rgba(win_accent[0], win_accent[1], win_accent[2], 0.72)
            } else if self.hovered {
                c_rgba(255, 255, 255, 0.28)
            } else {
                c_rgba(255, 255, 255, 0.13)
            };
            (bg, border, c_rgba(244, 246, 250, 1.0), c_rgba(168, 174, 184, 0.92))
        } else {
            let alpha = if self.hovered {
                (eff_opacity + 0.12).min(0.98)
            } else {
                eff_opacity
            };
            let bg = if is_crit {
                c_rgba(254, 226, 226, alpha)
            } else if is_warn {
                c_rgba(254, 243, 199, alpha)
            } else if self.hovered {
                c_rgba(255, 255, 255, alpha)
            } else {
                c_rgba(245, 247, 250, alpha)
            };
            let border = if is_crit {
                c_rgba(220, 38, 38, 0.75)
            } else if is_warn {
                c_rgba(217, 119, 6, 0.7)
            } else if self.hovered && cfg.theme.sync_windows_accent {
                c_rgba(win_accent[0], win_accent[1], win_accent[2], 0.65)
            } else if self.hovered {
                c_rgba(0, 0, 0, 0.20)
            } else {
                c_rgba(0, 0, 0, 0.11)
            };
            (bg, border, c_rgba(24, 24, 27, 1.0), c_rgba(92, 99, 112, 0.92))
        };

        unsafe {
            let rc = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            if self.render_target.BindDC(self.mem_dc, &rc).is_err() {
                return;
            }
            self.render_target.SetDpi(96.0 * scale, 96.0 * scale);
            let lw = w as f32 / scale;
            let lh = h as f32 / scale;

            self.render_target.BeginDraw();
            self.render_target.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));

            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: 0.75,
                    top: 0.75,
                    right: lw - 0.75,
                    bottom: lh - 0.75,
                },
                radiusX: cfg.pill.corner_radius,
                radiusY: cfg.pill.corner_radius,
            };

            let base_rt: ID2D1RenderTarget = self.render_target.cast().unwrap();
            if let Ok(bg_brush) = base_rt.CreateSolidColorBrush(&bg, None) {
                self.render_target.FillRoundedRectangle(&rr, &bg_brush);
            }
            if cfg.pill.show_border {
                if let Ok(bd_brush) = base_rt.CreateSolidColorBrush(&border, None) {
                    self.render_target.DrawRoundedRectangle(&rr, &bd_brush, 1.0, None);
                }
            }

            let active_metrics: Vec<_> = cfg.pill.metrics.iter().filter(|m| m.enabled).collect();
            let count = active_metrics.len().max(1);
            let pad_x = 8.0f32;
            let usable_w = (lw - pad_x * 2.0).max(20.0);
            let seg_w = usable_w / count as f32;

            let text_brush = base_rt.CreateSolidColorBrush(&text_primary, None).ok();
            let lbl_brush = base_rt.CreateSolidColorBrush(&text_secondary, None).ok();
            let sep_brush = base_rt
                .CreateSolidColorBrush(
                    &if is_dark {
                        c_rgba(255, 255, 255, 0.10)
                    } else {
                        c_rgba(0, 0, 0, 0.09)
                    },
                    None,
                )
                .ok();

            for (i, mc) in active_metrics.iter().enumerate() {
                let sx = pad_x + (i as f32) * seg_w;
                if i > 0 {
                    if let Some(sb) = &sep_brush {
                        self.render_target.DrawLine(
                            D2D_POINT_2F { x: sx - 3.0, y: 7.0 },
                            D2D_POINT_2F { x: sx - 3.0, y: lh - 7.0 },
                            sb,
                            1.0,
                            None,
                        );
                    }
                }

                let default_hex = match mc.kind {
                    PillMetricKind::Cpu | PillMetricKind::CpuPower => &cfg.theme.colors.cpu,
                    PillMetricKind::Gpu => &cfg.theme.colors.gpu,
                    PillMetricKind::GpuTemp => &cfg.theme.colors.gpu_temp,
                    PillMetricKind::Memory => &cfg.theme.colors.memory,
                    PillMetricKind::Disk => &cfg.theme.colors.disk,
                    PillMetricKind::Network => &cfg.theme.colors.net_recv,
                };
                let hex = mc.custom_color.as_deref().unwrap_or(default_hex);
                let accent = c_hex(hex, 1.0);
                let accent_fill = c_hex(hex, 0.28);

                let (val_text, pct, hist): (String, f32, Option<&VecDeque<f32>>) = match sample {
                    None => ("--".to_string(), 0.0, None),
                    Some(s) => match mc.kind {
                        PillMetricKind::Cpu => (
                            format!("{:.0}%", s.cpu.total_pct),
                            s.cpu.total_pct,
                            Some(&self.cpu_hist),
                        ),
                        PillMetricKind::CpuPower => {
                            if let Some(w) = s.cpu.package_power_w {
                                (format!("{:.0}W", w), (w / 200.0 * 100.0).clamp(0.0, 100.0), None)
                            } else {
                                ("--".to_string(), 0.0, None)
                            }
                        }
                        PillMetricKind::Gpu => {
                            let u = s.gpus.first().map(|g| g.util_pct).unwrap_or(0.0);
                            (format!("{:.0}%", u), u, Some(&self.gpu_hist))
                        }
                        PillMetricKind::GpuTemp => {
                            if let Some(t) = s.gpus.first().and_then(|g| g.temp_c) {
                                (format_temp(t, cfg.telemetry.temp_unit), t.clamp(0.0, 100.0), None)
                            } else {
                                ("--".to_string(), 0.0, None)
                            }
                        }
                        PillMetricKind::Memory => (
                            format!("{:.0}%", s.memory.used_pct),
                            s.memory.used_pct,
                            Some(&self.mem_hist),
                        ),
                        PillMetricKind::Disk => {
                            let d = s.disks.iter().map(|d| d.active_pct).fold(0.0f32, f32::max);
                            (format!("{:.0}%", d), d, Some(&self.disk_hist))
                        }
                        PillMetricKind::Network => {
                            let recv: f64 = s.network.iter().map(|n| n.recv_bps).sum();
                            let send: f64 = s.network.iter().map(|n| n.send_bps).sum();
                            let txt = format!(
                                "↓{} ↑{}",
                                format_net_compact(recv, cfg.telemetry.net_unit),
                                format_net_compact(send, cfg.telemetry.net_unit)
                            );
                            (txt, 0.0, None)
                        }
                    },
                };

                let mut tx = sx + 2.0;
                // Optional visual graphic on left of segment
                match mc.style {
                    PillMetricStyle::Sparkline if seg_w >= 54.0 => {
                        if let Some(hvals) = hist {
                            self.draw_sparkline(
                                tx,
                                (lh - 16.0) * 0.5,
                                24.0,
                                16.0,
                                hvals,
                                accent,
                                accent_fill,
                            );
                            tx += 28.0;
                        }
                    }
                    PillMetricStyle::Bars if seg_w >= 50.0 => {
                        if let Some(hvals) = hist {
                            self.draw_bars(tx, (lh - 16.0) * 0.5, 20.0, 16.0, hvals, accent);
                            tx += 24.0;
                        } else {
                            self.draw_bars(
                                tx,
                                (lh - 16.0) * 0.5,
                                14.0,
                                16.0,
                                &VecDeque::from([pct * 0.6, pct * 0.85, pct]),
                                accent,
                            );
                            tx += 18.0;
                        }
                    }
                    PillMetricStyle::Ring => {
                        self.draw_ring(tx + 8.0, lh * 0.5, 6.5, pct, accent, is_dark);
                        tx += 20.0;
                    }
                    _ => {
                        // Small colored status dot
                        if let Ok(dot_b) = base_rt.CreateSolidColorBrush(&accent, None) {
                            let ell = D2D1_ELLIPSE {
                                point: D2D_POINT_2F { x: tx + 3.0, y: lh * 0.5 },
                                radiusX: 2.5,
                                radiusY: 2.5,
                            };
                            self.render_target.FillEllipse(&ell, &dot_b);
                            tx += 9.0;
                        }
                    }
                }

                let text_w = (sx + seg_w - tx - 2.0).max(20.0);
                if mc.show_label && mc.kind != PillMetricKind::Network {
                    if let Some(lb) = &lbl_brush {
                        let wlbl: Vec<u16> = mc.kind.label().encode_utf16().collect();
                        let lrect = D2D_RECT_F {
                            left: tx,
                            top: 1.5,
                            right: tx + text_w,
                            bottom: lh * 0.44,
                        };
                        self.render_target.DrawText(
                            &wlbl,
                            &self.font_label,
                            &lrect,
                            lb,
                            Default::default(),
                            Default::default(),
                        );
                    }
                    if let Some(tb) = &text_brush {
                        let wval: Vec<u16> = val_text.encode_utf16().collect();
                        let vrect = D2D_RECT_F {
                            left: tx,
                            top: lh * 0.36,
                            right: tx + text_w,
                            bottom: lh - 1.5,
                        };
                        self.render_target.DrawText(
                            &wval,
                            &self.font_value,
                            &vrect,
                            tb,
                            Default::default(),
                            Default::default(),
                        );
                    }
                } else if let Some(tb) = &text_brush {
                    let wval: Vec<u16> = val_text.encode_utf16().collect();
                    let vrect = D2D_RECT_F {
                        left: tx,
                        top: 0.0,
                        right: tx + text_w,
                        bottom: lh,
                    };
                    self.render_target.DrawText(
                        &wval,
                        &self.font_value,
                        &vrect,
                        tb,
                        Default::default(),
                        Default::default(),
                    );
                }
            }

            let _ = self.render_target.EndDraw(None, None);

            // Push premultiplied ARGB bitmap to layered window
            let pt_dst = POINT { x, y };
            let size = SIZE { cx: w, cy: h };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                self.hwnd,
                HDC::default(),
                Some(&pt_dst),
                Some(&size),
                self.mem_dc,
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    }

    unsafe fn draw_sparkline(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        vals: &VecDeque<f32>,
        stroke: D2D1_COLOR_F,
        fill: D2D1_COLOR_F,
    ) {
        if vals.len() < 2 {
            return;
        }
        let Ok(geom): Result<ID2D1PathGeometry, _> = self.d2d_factory.CreatePathGeometry() else {
            return;
        };
        let Ok(sink) = geom.Open() else {
            return;
        };
        let step = w / (vals.len() - 1) as f32;
        let first_y = y + h * (1.0 - (vals[0] / 100.0).clamp(0.0, 1.0));
        sink.BeginFigure(D2D_POINT_2F { x, y: y + h }, D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLine(D2D_POINT_2F { x, y: first_y });
        for (i, &v) in vals.iter().enumerate().skip(1) {
            let py = y + h * (1.0 - (v / 100.0).clamp(0.0, 1.0));
            sink.AddLine(D2D_POINT_2F { x: x + i as f32 * step, y: py });
        }
        sink.AddLine(D2D_POINT_2F { x: x + w, y: y + h });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        let _ = sink.Close();
        let base_rt: ID2D1RenderTarget = self.render_target.cast().unwrap();
        if let Ok(fb) = base_rt.CreateSolidColorBrush(&fill, None) {
            self.render_target.FillGeometry(&geom, &fb, None);
        }

        // Stroke line on top
        if let Ok(line_geom) = self.d2d_factory.CreatePathGeometry() {
            if let Ok(ls) = line_geom.Open() {
                ls.BeginFigure(D2D_POINT_2F { x, y: first_y }, D2D1_FIGURE_BEGIN_HOLLOW);
                for (i, &v) in vals.iter().enumerate().skip(1) {
                    let py = y + h * (1.0 - (v / 100.0).clamp(0.0, 1.0));
                    ls.AddLine(D2D_POINT_2F { x: x + i as f32 * step, y: py });
                }
                ls.EndFigure(D2D1_FIGURE_END_OPEN);
                let _ = ls.Close();
                if let Ok(sb) = base_rt.CreateSolidColorBrush(&stroke, None) {
                    self.render_target.DrawGeometry(&line_geom, &sb, 1.25, None);
                }
            }
        }
    }

    unsafe fn draw_bars(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        vals: &VecDeque<f32>,
        color: D2D1_COLOR_F,
    ) {
        let count = vals.len().min(6);
        if count == 0 {
            return;
        }
        let base_rt: ID2D1RenderTarget = self.render_target.cast().unwrap();
        let Ok(brush) = base_rt.CreateSolidColorBrush(&color, None) else {
            return;
        };
        let gap = 1.2;
        let bw = ((w - gap * (count - 1) as f32) / count as f32).max(1.5);
        let start = vals.len().saturating_sub(count);
        for i in 0..count {
            let v = (vals[start + i] / 100.0).clamp(0.06, 1.0);
            let bh = h * v;
            let bx = x + i as f32 * (bw + gap);
            self.render_target.FillRectangle(
                &D2D_RECT_F {
                    left: bx,
                    top: y + h - bh,
                    right: bx + bw,
                    bottom: y + h,
                },
                &brush,
            );
        }
    }

    unsafe fn draw_ring(
        &self,
        cx: f32,
        cy: f32,
        r: f32,
        pct: f32,
        color: D2D1_COLOR_F,
        is_dark: bool,
    ) {
        let track_c = if is_dark {
            c_rgba(255, 255, 255, 0.16)
        } else {
            c_rgba(0, 0, 0, 0.12)
        };
        let base_rt: ID2D1RenderTarget = self.render_target.cast().unwrap();
        if let Ok(tb) = base_rt.CreateSolidColorBrush(&track_c, None) {
            let ell = D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: r,
                radiusY: r,
            };
            self.render_target.DrawEllipse(&ell, &tb, 2.0, None);
        }
        let frac = (pct / 100.0).clamp(0.01, 0.999);
        let segs = ((frac * 24.0).round() as usize).max(2);
        if let Ok(geom) = self.d2d_factory.CreatePathGeometry() {
            if let Ok(sink) = geom.Open() {
                let start_angle = -std::f32::consts::FRAC_PI_2;
                let total_angle = std::f32::consts::TAU * frac;
                let p0 = D2D_POINT_2F {
                    x: cx + r * start_angle.cos(),
                    y: cy + r * start_angle.sin(),
                };
                sink.BeginFigure(p0, D2D1_FIGURE_BEGIN_HOLLOW);
                for i in 1..=segs {
                    let a = start_angle + total_angle * (i as f32 / segs as f32);
                    sink.AddLine(D2D_POINT_2F {
                        x: cx + r * a.cos(),
                        y: cy + r * a.sin(),
                    });
                }
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                let _ = sink.Close();
                if let Ok(ab) = base_rt.CreateSolidColorBrush(&color, None) {
                    self.render_target.DrawGeometry(&geom, &ab, 2.1, None);
                }
            }
        }
    }
}

impl Drop for PillWindow {
    fn drop(&mut self) {
        let _ = (&self.dwrite_factory,);
        unsafe {
            if !self.old_obj.0.is_null() {
                SelectObject(self.mem_dc, self.old_obj);
            }
            if !self.bitmap.0.is_null() {
                let _ = DeleteObject(self.bitmap);
            }
            if !self.mem_dc.0.is_null() {
                let _ = DeleteDC(self.mem_dc);
            }
            if !self.hwnd.0.is_null() {
                let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(self.hwnd);
            }
        }
    }
}
