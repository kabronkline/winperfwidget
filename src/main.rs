#![windows_subsystem = "windows"]

#[allow(dead_code)]
mod config;
#[allow(dead_code)]
mod format;
mod history;
#[allow(dead_code)]
mod ipc;
#[allow(dead_code)]
mod model;
#[allow(dead_code)]
mod telemetry;
mod win32;

use ipc::{try_send_oneshot, ClientMsg};
use std::process::Command;
use std::time::Duration;
use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};

fn attach_parent_console_if_needed() {
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn spawn_ui_binary(mode: &str, tab: Option<&str>, smoke_secs: Option<u64>) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let ui_exe = exe.with_file_name("winperfwidget-ui.exe");
    let mut cmd = Command::new(ui_exe);
    cmd.arg("--ui").arg(mode);
    if let Some(t) = tab {
        cmd.arg("--tab").arg(t);
    }
    if let Some(s) = smoke_secs {
        cmd.arg("--smoke-secs").arg(s.to_string());
    }
    let _ = cmd.spawn();
}

fn run_diag_telemetry(out_path: Option<&str>, use_nvml: bool) {
    let mut log = String::new();
    use std::fmt::Write;
    let _ = writeln!(log, "=== WinPerfWidget Native Rust Telemetry Diagnostic (nvml={}) ===", use_nvml);
    let mut collector = telemetry::TelemetryCollector::new(use_nvml);
    let inv = collector.inventory();
    let _ = writeln!(log, "INVENTORY:");
    let _ = writeln!(log, "{}", serde_json::to_string_pretty(inv).unwrap_or_default());
    std::thread::sleep(Duration::from_millis(350));
    for i in 1..=2 {
        let s = collector.sample(true, |_| true);
        let _ = writeln!(log, "SAMPLE {}:", i);
        let _ = writeln!(
            log,
            "  CPU: {:.1}% (kernel {:.1}%) @ {:.2} GHz | pwr={:?}W ({} core pwrs) | {} cores {:?} mhz={:?} parked={} | C1/C2/C3={:.0}/{:.0}/{:.0}% | procs={} threads={} handles={} up={}s",
            s.cpu.total_pct,
            s.cpu.kernel_pct,
            s.cpu.speed_ghz,
            s.cpu.package_power_w,
            s.cpu.core_powers_w.len(),
            s.cpu.cores_pct.len(),
            s.cpu.cores_pct.iter().take(6).map(|v| format!("{:.0}", v)).collect::<Vec<_>>(),
            s.cpu.cores_mhz.iter().take(4).collect::<Vec<_>>(),
            s.cpu.cores_parked.iter().filter(|&&p| p).count(),
            s.cpu.c1_pct,
            s.cpu.c2_pct,
            s.cpu.c3_pct,
            s.cpu.processes,
            s.cpu.threads,
            s.cpu.handles,
            s.cpu.uptime_sec
        );
        let _ = writeln!(
            log,
            "  RAM: {:.1}% ({} / {}) commit={}/{} cached={} hw_res={}",
            s.memory.used_pct,
            format::format_bytes(s.memory.used_bytes),
            format::format_bytes(s.memory.total_bytes),
            format::format_bytes(s.memory.commit_used_bytes),
            format::format_bytes(s.memory.commit_limit_bytes),
            format::format_bytes(s.memory.cached_bytes),
            format::format_bytes(s.memory.hardware_reserved_bytes)
        );
        for d in &s.disks {
            let _ = writeln!(
                log,
                "  DISK {}: active={:.1}% read={} write={} iops={:.0}/{:.0} lat={:.2}ms q={:.1}",
                d.index,
                d.active_pct,
                format::format_rate_bytes(d.read_bps),
                format::format_rate_bytes(d.write_bps),
                d.read_iops,
                d.write_iops,
                d.avg_response_ms,
                d.queue_length
            );
        }
        for n in &s.network {
            let _ = writeln!(
                log,
                "  NET {}: up={} recv={} send={} link={}",
                n.id,
                n.is_up,
                format::format_net_rate(n.recv_bps, config::NetUnit::AutoBits),
                format::format_net_rate(n.send_bps, config::NetUnit::AutoBits),
                format::format_link_speed(n.link_speed_bps)
            );
        }
        for g in &s.gpus {
            let _ = writeln!(
                log,
                "  GPU {}: util={:.0}% mc={:.0}% vram={}/{} temp={:?}°C (slow={:?}/shut={:?}) pwr={:?}/{:?}W clk={:?}/{:?}MHz (max {:?}/{:?}) fan={:?}% ({:?} RPM) pcie=Gen{:?}/{:?} x{:?}/{:?} ps={:?} reasons={:?} 3D={:.1}%",
                g.index,
                g.util_pct,
                g.mem_ctrl_pct,
                format::format_bytes(g.vram_used_bytes),
                format::format_bytes(g.vram_total_bytes),
                g.temp_c,
                g.temp_slowdown_c,
                g.temp_shutdown_c,
                g.power_w,
                g.power_limit_w,
                g.core_clock_mhz,
                g.mem_clock_mhz,
                g.max_core_clock_mhz,
                g.max_mem_clock_mhz,
                g.fan_pct,
                g.fan_rpm,
                g.pcie_gen_cur,
                g.pcie_gen_max,
                g.pcie_width_cur,
                g.pcie_width_max,
                g.p_state,
                g.throttle_reasons,
                g.engines.d3d_pct
            );
        }
        let _ = writeln!(
            log,
            "  TOP PROCS ({}): {:?}",
            s.top_processes.len(),
            s.top_processes.iter().take(5).map(|p| format!("{}({:.1}%,{})", p.name, p.cpu_pct, format::format_bytes(p.mem_bytes))).collect::<Vec<_>>()
        );
        let _ = writeln!(
            log,
            "  SYS: fullscreen={} sys_light={} apps_light={} transp={} accent={:?} accent_light={:?} theme={:?} ext_src={:?} ({} readings)",
            s.system.is_fullscreen,
            s.system.system_light_theme,
            s.system.apps_light_theme,
            s.system.enable_transparency,
            s.system.accent_rgb,
            s.system.accent_light_rgb,
            s.system.windows_theme_name,
            s.ext_sensor_source,
            s.ext_sensors.len()
        );
        if i == 1 {
            std::thread::sleep(Duration::from_millis(1000));
        }
    }
    if let Some(p) = out_path {
        let _ = std::fs::write(p, &log);
    } else {
        attach_parent_console_if_needed();
        print!("{}", log);
    }
}

fn parse_protocol_tab(args: &[String]) -> Option<String> {
    for arg in args.iter().skip(1) {
        let lower = arg.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("winperfwidget://") {
            let trimmed = rest.trim_matches('/');
            if trimmed.is_empty() || trimmed == "open" {
                return Some("overview".to_string());
            }
            if let Some(tab) = trimmed.strip_prefix("tab/") {
                if !tab.is_empty() {
                    return Some(tab.to_string());
                }
            }
            return Some("overview".to_string());
        }
    }
    None
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let args: Vec<String> = std::env::args().collect();

    if let Some(pos) = args.iter().position(|a| a == "--diag-telemetry") {
        let out_path = args.get(pos + 1).map(|s| s.as_str()).filter(|s| !s.starts_with("--"));
        let use_nvml = args.iter().any(|a| a == "--nvml");
        run_diag_telemetry(out_path, use_nvml);
        return;
    }

    if args.iter().any(|a| a == "--quit") {
        let _ = try_send_oneshot(ClientMsg::QuitDaemon);
        return;
    }

    let smoke_secs: Option<u64> = args
        .iter()
        .position(|a| a == "--smoke-secs")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse().ok());

    if let Some(pos) = args.iter().position(|a| a == "--ui") {
        let mode = args.get(pos + 1).map(|s| s.as_str()).unwrap_or("flyout");
        let tab = args
            .iter()
            .position(|a| a == "--tab")
            .and_then(|i| args.get(i + 1))
            .map(|s| s.as_str());
        spawn_ui_binary(mode, tab, smoke_secs);
        return;
    }

    let protocol_tab = parse_protocol_tab(&args);
    let background = args.iter().any(|a| a == "--background");

    // Single-instance check: if daemon already runs, route protocol deep-link or toggle flyout!
    if let Some(ref tab) = protocol_tab {
        if try_send_oneshot(ClientMsg::OpenDashboard { tab: Some(tab.clone()) }) {
            return;
        }
    } else if try_send_oneshot(ClientMsg::ToggleFlyout) {
        return;
    }

    // Microsoft Store UX compliance: open the Dashboard automatically on first launch
    // (when no config.json exists yet) unless started silently via StartupTask (--background).
    let is_first_launch = !config::config_path(&config::app_data_dir()).exists();
    let initial_dashboard_tab = protocol_tab.or_else(|| {
        if is_first_launch && !background {
            Some("overview".to_string())
        } else {
            None
        }
    });

    win32::run_daemon(initial_dashboard_tab);
}
