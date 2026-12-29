use crate::format::{format_bytes, format_date_short, format_temp};
use crate::model::SensorCategory;
use crate::ui::dashboard::DashboardApp;
use crate::ui::theme::{card_frame, with_alpha, ResolvedPalette};
use crate::ui::views::cpu::{spec_row, stat_big};
use egui::{Rect, RichText, Sense, Vec2};

pub fn draw(app: &mut DashboardApp, ui: &mut egui::Ui, palette: &ResolvedPalette) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Sensors & Firmware").size(26.0).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::BOTTOM), |ui| {
            let board = if app.inventory.firmware.board_product.is_empty() {
                "System Board".to_string()
            } else {
                app.inventory.firmware.board_product.clone()
            };
            ui.label(RichText::new(board).size(15.5).color(palette.text_secondary));
        });
    });

    ui.add_space(10.0);

    // === SECTION 1: BUILT-IN ZERO-ADMIN SENSORS ===
    if let Some(s) = &app.latest {
        let temp_unit = app.config.telemetry.temp_unit;

        // CPU Power & Silicon Breakdown
        card_frame(palette).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("CPU Power & Silicon Sensors").size(14.0).strong().color(palette.cpu));
                ui.label(RichText::new("·  RAPL Energy Meter (Zero-Admin)").size(11.0).color(palette.text_secondary));
            });
            ui.add_space(8.0);

            let parked_cnt = s.cpu.cores_parked.iter().filter(|&&p| p).count();
            let active_cnt = s.cpu.cores_parked.len().saturating_sub(parked_cnt);
            let (min_mhz, avg_mhz, max_mhz) = if s.cpu.cores_mhz.is_empty() {
                (0u32, 0u32, 0u32)
            } else {
                let mn = *s.cpu.cores_mhz.iter().min().unwrap_or(&0);
                let mx = *s.cpu.cores_mhz.iter().max().unwrap_or(&0);
                let av = (s.cpu.cores_mhz.iter().map(|&v| v as u64).sum::<u64>() / s.cpu.cores_mhz.len() as u64) as u32;
                (mn, av, mx)
            };

            ui.horizontal_wrapped(|ui| {
                stat_big(
                    ui,
                    palette,
                    "Package Power",
                    &s.cpu
                        .package_power_w
                        .map(|w| format!("{:.1} W", w))
                        .unwrap_or_else(|| "N/A".into()),
                );
                ui.add_space(22.0);
                stat_big(ui, palette, "Avg Core MHz", &if avg_mhz > 0 { format!("{} MHz", avg_mhz) } else { "—".into() });
                ui.add_space(22.0);
                stat_big(ui, palette, "Min / Max MHz", &if max_mhz > 0 { format!("{} / {}", min_mhz, max_mhz) } else { "—".into() });
                ui.add_space(22.0);
                stat_big(
                    ui,
                    palette,
                    "Active / Parked LPs",
                    &if !s.cpu.cores_parked.is_empty() {
                        format!("{} / {}", active_cnt, parked_cnt)
                    } else {
                        "—".into()
                    },
                );
                ui.add_space(22.0);
                stat_big(ui, palette, "C1 / C2 / C3", &format!("{:.0}% / {:.0}% / {:.0}%", s.cpu.c1_pct, s.cpu.c2_pct, s.cpu.c3_pct));
                ui.add_space(22.0);
                stat_big(ui, palette, "Interrupts/s", &format!("{:.0}", s.cpu.interrupts_per_sec));
            });

            if !s.cpu.core_powers_w.is_empty() {
                ui.add_space(10.0);
                ui.label(RichText::new("Per-Core RAPL Power (Watts)").size(11.5).color(palette.text_secondary));
                ui.add_space(4.0);
                let max_w = s
                    .cpu
                    .core_powers_w
                    .iter()
                    .map(|(_, w)| *w)
                    .fold(10.0f32, f32::max);
                let cols = if s.cpu.core_powers_w.len() >= 8 { 2 } else { 1 };
                let per_col = (s.cpu.core_powers_w.len() + cols - 1) / cols;
                ui.columns(cols, |ui_cols| {
                    for (ci, col_ui) in ui_cols.iter_mut().enumerate() {
                        for i in (ci * per_col)..((ci + 1) * per_col).min(s.cpu.core_powers_w.len()) {
                            let (ref lbl, w) = s.cpu.core_powers_w[i];
                            col_ui.horizontal(|ui| {
                                ui.label(RichText::new(format!("{:<7}", lbl)).size(11.0).monospace());
                                let bw = (ui.available_width() - 58.0).max(60.0);
                                let (r, _) = ui.allocate_exact_size(Vec2::new(bw, 14.0), Sense::hover());
                                ui.painter().rect_filled(r, 3.0, palette.bg_elevated);
                                let frac = (w / max_w).clamp(0.02, 1.0);
                                ui.painter().rect_filled(
                                    Rect::from_min_size(r.min, Vec2::new(r.width() * frac, r.height())),
                                    3.0,
                                    palette.cpu,
                                );
                                ui.label(RichText::new(format!("{:4.1} W", w)).size(11.0).monospace());
                            });
                            col_ui.add_space(2.0);
                        }
                    }
                });
            }
        });

        ui.add_space(10.0);

        // Battery & Power Status (shown automatically on laptops / tablets)
        if s.system.battery.present {
            let b = &s.system.battery;
            card_frame(palette).show(ui, |ui| {
                ui.label(RichText::new("Battery & Power").size(14.0).strong().color(palette.disk));
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    stat_big(
                        ui,
                        palette,
                        "Charge",
                        &b.percent.map(|p| format!("{}%", p)).unwrap_or_else(|| "—".into()),
                    );
                    ui.add_space(22.0);
                    stat_big(
                        ui,
                        palette,
                        "Power Source",
                        if b.charging {
                            "AC (Charging)"
                        } else if b.ac_online {
                            "AC Connected"
                        } else {
                            "On Battery"
                        },
                    );
                    if let Some(sec) = b.remaining_sec {
                        ui.add_space(22.0);
                        let h = sec / 3600;
                        let m = (sec % 3600) / 60;
                        stat_big(ui, palette, "Est. Remaining", &format!("{}h {:02}m", h, m));
                    }
                });
            });
            ui.add_space(10.0);
        }

        // GPU Thermals, Cooling & PCIe
        if let Some(g) = s.gpus.first() {
            card_frame(palette).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("GPU Thermals, Cooling & PCIe").size(14.0).strong().color(palette.gpu));
                    ui.label(RichText::new("·  Live").size(11.0).color(palette.text_secondary));
                });
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    stat_big(
                        ui,
                        palette,
                        "Core Temp",
                        &g.temp_c.map(|t| format_temp(t, temp_unit)).unwrap_or_else(|| "—".into()),
                    );
                    ui.add_space(22.0);
                    stat_big(
                        ui,
                        palette,
                        "Slowdown / Shutdown",
                        &match (g.temp_slowdown_c, g.temp_shutdown_c) {
                            (Some(sl), Some(sh)) => format!("{} / {}", format_temp(sl, temp_unit), format_temp(sh, temp_unit)),
                            _ => "—".into(),
                        },
                    );
                    ui.add_space(22.0);
                    stat_big(
                        ui,
                        palette,
                        "Fan Speed",
                        &match (g.fan_pct, g.fan_rpm) {
                            (Some(p), Some(rpm)) => format!("{:.0}% ({} RPM)", p, rpm),
                            (Some(p), None) => format!("{:.0}%", p),
                            _ => "—".into(),
                        },
                    );
                    ui.add_space(22.0);
                    stat_big(
                        ui,
                        palette,
                        "Power / Limit",
                        &match (g.power_w, g.power_limit_w) {
                            (Some(w), Some(l)) => format!("{:.1} / {:.0} W", w, l),
                            _ => g.power_pct.map(|p| format!("{p:.0}%")).unwrap_or_else(|| "—".into()),
                        },
                    );
                    ui.add_space(22.0);
                    stat_big(
                        ui,
                        palette,
                        "PCIe Link",
                        &match (g.pcie_gen_cur, g.pcie_gen_max, g.pcie_width_cur, g.pcie_width_max) {
                            (Some(gc), Some(gm), Some(wc), Some(wm)) => format!("Gen {}/{} ×{}/{}", gc, gm, wc, wm),
                            _ => "—".into(),
                        },
                    );
                });
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Clocks: Core {} / {} MHz   ·   Mem {} / {} MHz   ·   P-State: {}",
                            g.core_clock_mhz.map(|v| v.to_string()).unwrap_or_else(|| "—".into()),
                            g.max_core_clock_mhz.map(|v| v.to_string()).unwrap_or_else(|| "—".into()),
                            g.mem_clock_mhz.map(|v| v.to_string()).unwrap_or_else(|| "—".into()),
                            g.max_mem_clock_mhz.map(|v| v.to_string()).unwrap_or_else(|| "—".into()),
                            g.p_state.as_deref().unwrap_or("—"),
                        ))
                        .size(11.5)
                        .color(palette.text_secondary),
                    );
                });
                if !g.throttle_reasons.is_empty() {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Clock Reasons:").size(11.0).color(palette.text_secondary));
                        for r in &g.throttle_reasons {
                            egui::Frame::none()
                                .fill(with_alpha(palette.warn, 0.16))
                                .stroke(egui::Stroke::new(1.0_f32, with_alpha(palette.warn, 0.5)))
                                .rounding(egui::Rounding::same(4.0))
                                .inner_margin(egui::Margin::symmetric(6.0, 2.0))
                                .show(ui, |ui| {
                                    ui.label(RichText::new(r).size(10.5).color(palette.warn));
                                });
                        }
                    });
                }
            });
        }
    }

    ui.add_space(10.0);

    // === SECTION 2: UEFI, BIOS & MOTHERBOARD FIRMWARE ===
    let fw = &app.inventory.firmware;
    card_frame(palette).show(ui, |ui| {
        ui.label(RichText::new("UEFI, BIOS & Motherboard Firmware (SMBIOS)").size(14.0).strong().color(palette.accent));
        ui.add_space(6.0);
        ui.columns(2, |cols| {
            egui::Grid::new("fw_left").num_columns(2).spacing([18.0, 4.0]).show(&mut cols[0], |ui| {
                spec_row(ui, palette, "Motherboard:", &format!("{} {}", fw.board_manufacturer, fw.board_product));
                spec_row(ui, palette, "Board Version:", if fw.board_version.is_empty() { "—" } else { &fw.board_version });
                spec_row(ui, palette, "BIOS Vendor:", if fw.bios_vendor.is_empty() { "—" } else { &fw.bios_vendor });
                spec_row(ui, palette, "BIOS Version:", if fw.bios_version.is_empty() { "—" } else { &fw.bios_version });
                spec_row(ui, palette, "BIOS Date:", if fw.bios_date.is_empty() { "—" } else { &fw.bios_date });
            });
            egui::Grid::new("fw_right").num_columns(2).spacing([18.0, 4.0]).show(&mut cols[1], |ui| {
                spec_row(ui, palette, "Firmware Mode:", if fw.uefi_supported { "UEFI" } else { "Legacy BIOS" });
                spec_row(
                    ui,
                    palette,
                    "Secure Boot:",
                    match fw.secure_boot_enabled {
                        Some(true) => "Enabled",
                        Some(false) => "Disabled",
                        None => "Unknown",
                    },
                );
                spec_row(
                    ui,
                    palette,
                    "UEFI POST Time:",
                    &fw.uefi_post_time_ms
                        .map(|ms| format!("{:.2} s ({} ms)", ms as f32 / 1000.0, ms))
                        .unwrap_or_else(|| "—".into()),
                );
                spec_row(
                    ui,
                    palette,
                    "CPU Socket / BCLK:",
                    &format!(
                        "{} ({} MHz)",
                        if fw.cpu_socket.is_empty() { "—" } else { &fw.cpu_socket },
                        fw.cpu_ext_clock_mhz
                    ),
                );
                spec_row(
                    ui,
                    palette,
                    "TPM:",
                    if fw.tpm_present {
                        if fw.tpm_description.is_empty() { "Present" } else { &fw.tpm_description }
                    } else {
                        "Not detected"
                    },
                );
            });
        });

        if !app.inventory.memory.modules.is_empty() {
            ui.add_space(6.0);
            ui.label(RichText::new("Memory Modules (SMBIOS Type 17)").size(11.5).color(palette.text_secondary));
            for m in &app.inventory.memory.modules {
                let volt = if m.voltage_mv > 0 {
                    format!(" · {:.2} V", m.voltage_mv as f32 / 1000.0)
                } else {
                    String::new()
                };
                ui.label(
                    RichText::new(format!(
                        "• {}  —  {} {} @ {} MT/s{volt}  {}",
                        m.locator,
                        format_bytes(m.capacity_bytes),
                        m.memory_type,
                        m.speed_mts,
                        m.part_number
                    ))
                    .size(11.5),
                );
            }
        }

        if !fw.acpi_tables.is_empty() {
            ui.add_space(6.0);
            ui.label(RichText::new(format!("ACPI Tables ({}): {}", fw.acpi_tables.len(), fw.acpi_tables.join(", "))).size(10.5).color(palette.text_secondary));
        }
    });

    draw_tpm(app, ui, palette);

    ui.add_space(10.0);

    // === SECTION 3: MOTHERBOARD FANS, VRM/CHIPSET TEMPS & VOLTAGES (BRIDGE) ===
    card_frame(palette).show(ui, |ui| {
        if let Some(s) = &app.latest {
            if let Some(src) = &s.ext_sensor_source {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Motherboard Fans, Temps & Voltages").size(14.0).strong());
                    ui.label(RichText::new(format!("● Connected: {}", src)).size(11.5).color(palette.disk));
                });
                ui.add_space(8.0);
                for (cat, title, col) in [
                    (SensorCategory::Fan, "Fans (RPM)", palette.cpu),
                    (SensorCategory::Temperature, "Temperatures", palette.gpu_temp),
                    (SensorCategory::Voltage, "Voltages", palette.memory),
                    (SensorCategory::Power, "Power Readings", palette.warn),
                    (SensorCategory::Clock, "Clocks", palette.accent),
                ] {
                    let items: Vec<_> = s.ext_sensors.iter().filter(|e| e.category == cat).collect();
                    if items.is_empty() {
                        continue;
                    }
                    ui.label(RichText::new(title).size(12.5).strong().color(col));
                    egui::Grid::new(format!("ext_cat_{:?}", cat))
                        .num_columns(5)
                        .striped(true)
                        .spacing([18.0, 3.0])
                        .show(ui, |ui| {
                            ui.label(RichText::new("Sensor").size(11.0).color(palette.text_secondary));
                            ui.label(RichText::new("Device").size(11.0).color(palette.text_secondary));
                            ui.label(RichText::new("Current").size(11.0).color(palette.text_secondary));
                            ui.label(RichText::new("Min").size(11.0).color(palette.text_secondary));
                            ui.label(RichText::new("Max").size(11.0).color(palette.text_secondary));
                            ui.end_row();
                            for item in items.iter().take(40) {
                                ui.label(RichText::new(&item.label).size(11.5));
                                ui.label(RichText::new(&item.device).size(10.5).color(palette.text_secondary));
                                ui.label(RichText::new(format!("{:.1} {}", item.value, item.unit)).size(11.5).monospace().strong());
                                ui.label(RichText::new(format!("{:.1}", item.min)).size(11.0).monospace().color(palette.text_secondary));
                                ui.label(RichText::new(format!("{:.1}", item.max)).size(11.0).monospace().color(palette.text_secondary));
                                ui.end_row();
                            }
                        });
                    ui.add_space(6.0);
                }
                return;
            }
        }

        ui.label(RichText::new("Motherboard Fans, VRM/Chipset Temps & Voltages").size(14.0).strong());
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Windows 11 blocks non-admin user-mode access to Ring-0 Super I/O chips (e.g., Nuvoton NCT6687D for CPU_FAN, PUMP_FAN, SYS_FAN, VRM/Chipset temps, and CPU Tctl/Tdie). \
                Performance automatically connects with zero bloat whenever either of these shared-memory bridges is active:"
            )
            .size(11.5)
            .color(palette.text_secondary),
        );
        ui.add_space(6.0);
        ui.label(RichText::new("• HWiNFO64: Settings → Shared Memory Support → Enable (uses modern signed driver / PawnIO).").size(11.5));
        ui.label(RichText::new("• AIDA64: Preferences → Hardware Monitoring → External Applications → Enable Shared Memory.").size(11.5));
        ui.label(RichText::new("• Running Performance elevated also enables native NVMe SSD temperature reads automatically.").size(11.5).color(palette.text_secondary));
    });
}

fn draw_tpm(app: &mut DashboardApp, ui: &mut egui::Ui, palette: &ResolvedPalette) {
    let Some(tpm) = app.tpm.get().filter(|t| !t.chip.is_empty()) else {
        return;
    };
    let small = |text: String| RichText::new(text).size(11.5).color(palette.text_secondary);
    ui.add_space(10.0);
    card_frame(palette).show(ui, |ui| {
        ui.label(RichText::new("Security Chip (TPM)").size(14.0).strong().color(palette.accent));
        ui.add_space(8.0);
        ui.columns(2, |cols| {
            egui::Grid::new("tpm_chip").num_columns(2).spacing([18.0, 4.0]).show(&mut cols[0], |ui| {
                for (label, value) in &tpm.chip {
                    spec_row(ui, palette, label, value);
                }
            });

            let ui = &mut cols[1];
            ui.label(RichText::new("Recorded uses, last 30 days").size(12.5).strong());
            if tpm.uses.is_empty() {
                ui.label(small("None".into()));
            } else {
                let mut totals: Vec<(&str, usize)> = Vec::new();
                for tpm_use in &tpm.uses {
                    match totals.iter_mut().find(|t| t.0 == tpm_use.what) {
                        Some(total) => total.1 += 1,
                        None => totals.push((tpm_use.what, 1)),
                    }
                }
                let totals: Vec<_> = totals.iter().map(|(what, n)| format!("{what}: {n}")).collect();
                ui.label(small(totals.join("  ·  ")));
                ui.add_space(4.0);
                let list = egui::ScrollArea::vertical().id_salt("tpm_uses").auto_shrink([false, true]);
                list.min_scrolled_height(170.0).max_height(170.0).show(ui, |ui| {
                    egui::Grid::new("tpm_uses").num_columns(3).striped(true).spacing([18.0, 3.0]).show(ui, |ui| {
                        for tpm_use in &tpm.uses {
                            ui.label(small(format_date_short(tpm_use.at_ms)));
                            ui.label(RichText::new(tpm_use.what).size(11.5));
                            ui.label(RichText::new(&tpm_use.program).size(11.5).strong());
                            ui.end_row();
                        }
                    });
                });
            }
        });
        ui.add_space(6.0);
        ui.label(small(
            "From the event logs of Windows, which record passkeys, startup checks, and Windows Hello sign-ins if their key is in this chip. \
            Windows does not tell how busy the chip is, and shows other uses to administrators only."
                .into(),
        ));
    });
}
