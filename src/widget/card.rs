//! What the widget shows: an Adaptive Card template and the data that fills it.
//!
//! The Widgets board picks the parts of the template for the widget's size and theme by itself, so the
//! data holds everything for all of them.

use crate::config::{find_preset, parse_hex_rgb, rgb_to_hex, AlertRule, AppConfig, ThemeMode};
use crate::format::{format_bytes, format_bytes_gb, format_ghz, format_net_rate, format_rate_bytes, format_temp};
use crate::model::{DiskInventory, DiskSample, HistoryPoint, TelemetrySample};
use serde_json::{json, Value};
use std::fmt::Write;

pub const TEMPLATE: &str = include_str!("card.json");

/// How much time the charts show.
pub const WINDOW_MS: u64 = 60_000;
/// The charts are interrupted where no reading was taken for this long, for example during a pause. The
/// longest regular interval is 5 seconds.
const GAP_MS: u64 = 12_000;

/// The large widget has room for this many lines about volumes and processes together.
const LINES: usize = 8;
const VOLUMES: usize = 3;
/// The smallest full scale of the network chart, in bytes per second.
const MIN_NET_SCALE: f64 = 10_000.0;

/// One moment in the charts.
#[derive(Clone, Copy, Default)]
pub struct Point {
    pub ts: u64,
    cpu: f64,
    memory: f64,
    gpu: f64,
    disk: f64,
    recv: f64,
    send: f64,
}

impl From<&HistoryPoint> for Point {
    fn from(p: &HistoryPoint) -> Self {
        Self {
            ts: p.ts,
            cpu: p.cpu_pct.into(),
            memory: p.mem_pct.into(),
            gpu: p.gpu_pct.into(),
            disk: p.disk_active_pct.iter().fold(0.0, |max, (_, v)| f64::from(*v).max(max)),
            recv: p.net_recv_bps,
            send: p.net_send_bps,
        }
    }
}

/// The colors of the charts in one theme.
struct Colors {
    cpu: String,
    memory: String,
    gpu: String,
    disk: String,
    recv: String,
    send: String,
}

impl Colors {
    /// The user's own colors where they belong to this theme, otherwise the standard ones.
    fn new(cfg: &AppConfig, dark: bool) -> Self {
        // Settings are free text, and a color goes into the picture as it is.
        let hex = |c: &str| {
            let (r, g, b) = parse_hex_rgb(c);
            rgb_to_hex(r, g, b)
        };
        if cfg.theme.mode == ThemeMode::Custom || find_preset(&cfg.theme.preset_id).is_dark == dark {
            let c = &cfg.theme.colors;
            Self {
                cpu: hex(&c.cpu),
                memory: hex(&c.memory),
                gpu: hex(&c.gpu),
                disk: hex(&c.disk),
                recv: hex(&c.net_recv),
                send: hex(&c.net_send),
            }
        } else {
            let c = find_preset(if dark { "win11-dark" } else { "win11-light" });
            Self {
                cpu: hex(c.cpu),
                memory: hex(c.memory),
                gpu: hex(c.gpu),
                disk: hex(c.disk),
                recv: hex(c.net_recv),
                send: hex(c.net_send),
            }
        }
    }
}

type Series<'a> = (fn(&Point) -> f64, fn(&Colors) -> &str);

/// A chart of the last minute as an SVG picture. Only the first series is filled.
///
/// At times the board draws the pictures of a new card slightly later than the rest. So that this is hardly
/// visible, the background is not part of the picture: the card draws it with the color from [`plate`].
fn chart(history: &[Point], max: f64, series: &[Series], colors: &Colors) -> String {
    // Drawn with 10 units per second. The picture is twice as large as the medium widget shows it, for
    // sharp lines on displays with a high resolution.
    let mut svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='260' height='98' viewBox='0 0 600 226'>\
         <path d='M0 57H600M0 113H600M0 170H600M120 0V226M240 0V226M360 0V226M480 0V226' \
         stroke='{}' stroke-opacity='.16' stroke-width='3' fill='none'/>",
        series[0].1(colors)
    );
    let now = history.last().map_or(0, |p| p.ts);
    for (i, (value, color)) in series.iter().enumerate() {
        let at = |p: &Point| {
            let x = 600 - (now.saturating_sub(p.ts).min(WINDOW_MS) / 100) as i64;
            (x, 222 - (value(p) / max * 218.0).clamp(0.0, 218.0).round() as i64)
        };
        let (mut line, mut area) = (String::new(), String::new());
        for part in history.chunk_by(|a, b| b.ts.saturating_sub(a.ts) < GAP_MS).filter(|part| part.len() > 1) {
            let start = at(&part[0]);
            let mut last = start;
            let from = line.len();
            let _ = write!(line, "M{} {}l", start.0, start.1);
            for (x, y) in part[1..].iter().map(at) {
                let _ = write!(line, "{} {} ", x - last.0, y - last.1);
                last = (x, y);
            }
            let _ = write!(area, "{}V226H{}Z", &line[from..], start.0);
        }
        let color = color(colors);
        if i == 0 {
            let _ = write!(svg, "<path d='{area}' fill='{color}' fill-opacity='.2'/>");
        }
        let _ = write!(
            svg,
            "<path d='{line}' stroke='{color}' stroke-width='7' stroke-linejoin='round' fill='none'/>"
        );
    }
    svg += "</svg>";
    svg
}

/// The background of a chart or bar: its color, mostly transparent.
fn plate(color: &str) -> String {
    format!("#20{}", &color[1..])
}

/// A bar that is filled from the left. `share` is between 0 and 1.
fn bar(share: f64, color: &str) -> String {
    format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='200' height='16' viewBox='0 0 200 16'>\
         <path d='M0 0H{:.0}V16H0Z' fill='{color}'/></svg>",
        (share * 200.0).clamp(0.0, 200.0)
    )
}

/// The form in which the board takes a picture that is part of the data.
fn picture(svg: &str) -> String {
    format!("data:image/svg+xml;base64,{}", base64(svg.as_bytes()))
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = u32::from_be_bytes([0, b[0], b[1], b[2]]);
        for i in 0..4 {
            out.push(match i <= chunk.len() {
                true => ALPHABET[(n >> (18 - 6 * i)) as usize & 63] as char,
                false => '=',
            });
        }
    }
    out
}

/// The text color that goes with a value. `None` stands for a value that this PC does not have.
fn alert(checks: &[(Option<f32>, &AlertRule)]) -> &'static str {
    let over = |limit: fn(&AlertRule) -> f32| {
        checks.iter().any(|(v, rule)| rule.enabled && v.is_some_and(|v| v >= limit(rule)))
    };
    if over(|r| r.critical) {
        "attention"
    } else if over(|r| r.warning) {
        "warning"
    } else {
        "default"
    }
}

/// The data for [`TEMPLATE`]. Without a sample, every value is a dash.
pub fn data(
    cfg: &AppConfig,
    disks: &[DiskInventory],
    latest: Option<&TelemetrySample>,
    history: &[Point],
    paused: bool,
) -> String {
    let light = Colors::new(cfg, false);
    let dark = Colors::new(cfg, true);
    // The texts are the value itself, a note above it and a line below the chart.
    let cell = |name: &str, tab: &str, texts: [Option<String>; 3], color: &str, max: f64, series: &[Series]| {
        let [value, note, more] = texts;
        let note = note.unwrap_or_default();
        json!({
            "name": name,
            "tab": tab,
            "value": value.as_deref().unwrap_or("–"),
            "note": note,
            // The small widget has room for one reading.
            "brief": note.split(" · ").next(),
            "more": more.unwrap_or_default(),
            "color": color,
            "light": picture(&chart(history, max, series, &light)),
            "dark": picture(&chart(history, max, series, &dark)),
            "lightPlate": plate(series[0].1(&light)),
            "darkPlate": plate(series[0].1(&dark)),
        })
    };
    // Two readings of the same thing with a dot between them, if the PC has both.
    let join = |a: Option<String>, b: Option<String>| match (a, b) {
        (Some(a), Some(b)) => Some(format!("{a} · {b}")),
        (a, b) => a.or(b),
    };
    let watts = |v: f32| format!("{v:.0} W");
    let percent = |v: f32| format!("{v:.0}%");
    let units = &cfg.telemetry;
    let alerts = &cfg.alerts;

    let cpu = latest.map(|s| &s.cpu);
    let memory = latest.map(|s| &s.memory);
    let gpu = latest.and_then(|s| s.gpus.first());
    let total = |rate: fn(&crate::model::NetworkSample) -> f64| latest.map(|s| s.network.iter().map(rate).sum::<f64>());
    let net_peak = history.iter().fold(0.0f64, |max, p| max.max(p.recv).max(p.send));
    let net_max = net_peak.max(MIN_NET_SCALE);

    let cpu_pct = cpu.map(|c| c.total_pct);
    let memory_pct = memory.map(|m| m.used_pct);
    let mut cells = vec![
        cell(
            "CPU",
            "cpu",
            [
                cpu_pct.map(percent),
                join(cpu.map(|c| format_ghz(c.speed_ghz)), cpu.and_then(|c| c.package_power_w).map(watts)),
                cpu.map(|c| format!("{} processes", c.processes)),
            ],
            alert(&[(cpu_pct, &alerts.cpu_pct)]),
            100.0,
            &[(|p| p.cpu, |c| &c.cpu)],
        ),
        cell(
            "Memory",
            "memory",
            [
                memory_pct.map(percent),
                memory.map(|m| format_bytes(m.used_bytes)),
                memory.map(|m| format!("{} available", format_bytes(m.available_bytes))),
            ],
            alert(&[(memory_pct, &alerts.mem_pct)]),
            100.0,
            &[(|p| p.memory, |c| &c.memory)],
        ),
    ];
    // A PC without a supported GPU shows its busiest disk instead.
    if latest.is_some() && gpu.is_none() {
        let busiest = latest.and_then(|s| s.disks.iter().max_by(|a, b| a.active_pct.total_cmp(&b.active_pct)));
        let active = busiest.map(|d| d.active_pct);
        cells.push(cell(
            "Disk",
            "disk-0",
            [
                active.map(percent),
                busiest.map(|d| format_rate_bytes(d.read_bps + d.write_bps)),
                busiest.map(|d| format!("{:.1} ms response", d.avg_response_ms)),
            ],
            alert(&[(active, &alerts.disk_pct)]),
            100.0,
            &[(|p| p.disk, |c| &c.disk)],
        ));
    } else {
        let temp = gpu.and_then(|g| g.temp_c);
        cells.push(cell(
            "GPU",
            "gpu-0",
            [
                gpu.map(|g| percent(g.util_pct)),
                join(temp.map(|t| format_temp(t, units.temp_unit)), gpu.and_then(|g| g.power_w).map(watts)),
                gpu.filter(|g| g.vram_total_bytes > 0).map(|g| {
                    format!("{} of {} GB VRAM", format_bytes_gb(g.vram_used_bytes), format_bytes_gb(g.vram_total_bytes))
                }),
            ],
            alert(&[(gpu.map(|g| g.util_pct), &alerts.gpu_pct), (temp, &alerts.gpu_temp_c)]),
            100.0,
            &[(|p| p.gpu, |c| &c.gpu)],
        ));
    }
    cells.push(cell(
        "Network",
        "net-0",
        [
            total(|n| n.recv_bps).map(|v| format!("↓ {}", format_net_rate(v, units.net_unit))),
            total(|n| n.send_bps).map(|v| format!("↑ {}", format_net_rate(v, units.net_unit))),
            latest.map(|_| format!("{} peak", format_net_rate(net_peak, units.net_unit))),
        ],
        "default",
        net_max * 1.15,
        &[(|p| p.recv, |c| &c.recv), (|p| p.send, |c| &c.send)],
    ));

    let mut volumes: Vec<_> = disks
        .iter()
        .flat_map(|d| d.volumes.iter().map(move |v| (d.index, v)))
        .filter(|(_, v)| v.total_bytes > 0)
        .collect();
    volumes.sort_by_key(|(_, v)| &v.letter);
    let volumes: Vec<Value> = volumes
        .into_iter()
        .take(VOLUMES)
        .map(|(disk, v)| {
            let used = 1.0 - v.free_bytes as f64 / v.total_bytes as f64;
            json!({
                "name": v.letter,
                "tab": format!("disk-{disk}"),
                "free": format!("{} free", format_bytes(v.free_bytes)),
                "size": format!("of {}", format_bytes(v.total_bytes)),
                "light": picture(&bar(used, &light.disk)),
                "dark": picture(&bar(used, &dark.disk)),
                "lightPlate": plate(&light.disk),
                "darkPlate": plate(&dark.disk),
            })
        })
        .collect();
    let disk_total = |rate: fn(&DiskSample) -> f64| latest.map_or(0.0, |s| s.disks.iter().map(rate).sum());

    let processes: Vec<Value> = latest
        .map_or(&[][..], |s| &s.top_processes)
        .iter()
        .take(LINES - volumes.len())
        .map(|p| {
            json!({
                "name": p.name,
                "cpu": format!("{:.1}%", p.cpu_pct),
                "memory": format_bytes(p.mem_bytes),
            })
        })
        .collect();
    json!({
        "paused": paused,
        "cells": cells,
        "volumes": volumes,
        "disks": !volumes.is_empty(),
        "diskTab": volumes.first().map_or(&json!(""), |v| &v["tab"]),
        "diskRead": format_rate_bytes(disk_total(|d| d.read_bps)),
        "diskWrite": format_rate_bytes(disk_total(|d| d.write_bps)),
        "processes": processes,
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{GpuSample, NetworkSample, ProcessSample, VolumeInfo};

    fn sample() -> TelemetrySample {
        let mut s = TelemetrySample { ts: 60_000, ..Default::default() };
        s.cpu.total_pct = 96.0;
        s.memory.used_pct = 90.0;
        s.gpus = vec![GpuSample { util_pct: 7.0, temp_c: Some(50.0), ..Default::default() }];
        s.network = vec![NetworkSample { recv_bps: 125_000.0, ..Default::default() }; 2];
        s.top_processes = vec![ProcessSample { name: "a \"b\".exe".into(), ..Default::default() }; 9];
        s
    }

    fn disk(letters: &[&str]) -> DiskInventory {
        let volume = |l: &&str| VolumeInfo { letter: l.to_string(), total_bytes: 400 << 30, free_bytes: 100 << 30, ..Default::default() };
        DiskInventory { index: 1, volumes: letters.iter().map(volume).collect(), ..Default::default() }
    }

    fn parse_with(disks: &[DiskInventory], latest: Option<&TelemetrySample>) -> Value {
        serde_json::from_str(&data(&AppConfig::default(), disks, latest, &[], false)).unwrap()
    }

    fn parse(latest: Option<&TelemetrySample>) -> Value {
        parse_with(&[disk(&["C:", "D:"])], latest)
    }

    /// Checks that the data has every name that the template uses, because the board shows the plain
    /// `${name}` otherwise.
    fn check_names(part: &Value, scope: &Value) {
        match part {
            Value::Object(fields) => {
                let list = fields.get("$data").and_then(Value::as_str);
                let scope = match list.map(|l| l.trim_start_matches("${").trim_end_matches('}')) {
                    Some(list) => &scope[list][0],
                    None => scope,
                };
                assert!(scope.is_object(), "no data for {list:?}");
                fields.iter().filter(|(k, _)| *k != "$data").for_each(|(_, v)| check_names(v, scope));
            }
            Value::Array(items) => items.iter().for_each(|v| check_names(v, scope)),
            Value::String(text) => {
                for expression in text.split("${").skip(1).filter_map(|t| t.split('}').next()) {
                    // Text in quotes is not a name.
                    let code: String = expression.split('"').step_by(2).collect();
                    let names = code.split(|c: char| !c.is_alphanumeric() && c != '$' && c != '.');
                    for name in names.filter(|n| n.starts_with(char::is_alphabetic)) {
                        if !matches!(name, "if" | "true" | "false") {
                            assert!(scope.get(name).is_some(), "{name} in {text}");
                        }
                    }
                }
            }
            _ => {}
        }
    }

    #[test]
    fn test_data_has_every_name_in_the_template() {
        let template: Value = serde_json::from_str(TEMPLATE).unwrap();
        check_names(&template, &parse(Some(&sample())));
    }

    #[test]
    fn test_data_shows_the_sample() {
        let d = parse(Some(&sample()));
        let shown: Vec<_> = d["cells"].as_array().unwrap().iter().map(|c| (&c["name"], &c["value"], &c["color"])).collect();
        assert_eq!(
            json!(shown),
            json!([
                ["CPU", "96%", "attention"],
                ["Memory", "90%", "warning"],
                ["GPU", "7%", "default"],
                ["Network", "↓ 2.0 Mbps", "default"],
            ])
        );
        assert_eq!(d["volumes"][1]["name"], "D:");
        assert_eq!(d["volumes"][1]["free"], "100 GB free");

        let without_gpu = parse(Some(&TelemetrySample { gpus: vec![], ..sample() }));
        assert_eq!(without_gpu["cells"][2]["name"], "Disk");
        assert_eq!(parse(None)["cells"][2]["value"], "–");
    }

    #[test]
    fn test_volumes_and_processes_share_the_room() {
        let lines = |disks: &[DiskInventory]| {
            let d = parse_with(disks, Some(&sample()));
            (d["volumes"].as_array().unwrap().len(), d["processes"].as_array().unwrap().len())
        };
        assert_eq!(lines(&[]), (0, 8));
        assert_eq!(lines(&[disk(&["C:"]), disk(&["D:"])]), (2, 6));
        assert_eq!(lines(&[disk(&["C:", "D:", "E:", "F:", "G:"])]), (3, 5));
        // An empty card reader has a letter, but no size.
        let mut empty = disk(&["C:", "H:"]);
        empty.volumes[1].total_bytes = 0;
        assert_eq!(lines(&[empty]), (1, 7));
    }

    #[test]
    fn test_volumes_are_in_the_order_of_their_letters() {
        let d = parse_with(&[disk(&["D:", "F:"]), disk(&["C:"])], None);
        let names: Vec<_> = d["volumes"].as_array().unwrap().iter().map(|v| v["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["C:", "D:", "F:"]);
    }

    #[test]
    fn test_notes() {
        let mut s = sample();
        s.cpu.speed_ghz = 4.5;
        s.cpu.package_power_w = Some(65.0);
        s.gpus[0].vram_used_bytes = 3 << 30;
        s.gpus[0].vram_total_bytes = 16 << 30;
        let cells = parse(Some(&s))["cells"].clone();
        assert_eq!((&cells[0]["note"], &cells[0]["brief"]), (&json!("4.50 GHz · 65 W"), &json!("4.50 GHz")));
        assert_eq!((&cells[2]["note"], &cells[2]["more"]), (&json!("50°C"), &json!("3.0 of 16.0 GB VRAM")));
    }

    #[test]
    fn test_bar() {
        assert!(bar(0.75, "#123456").contains("<path d='M0 0H150V16H0Z' fill='#123456'/>"));
        assert!(bar(1.2, "#123456").contains("H200V16"));
    }

    #[test]
    fn test_chart() {
        let at = |ts, cpu| Point { ts, cpu, ..Default::default() };
        let draw = |history: &[Point]| {
            chart(history, 100.0, &[(|p| p.cpu, |_| "#123456")], &Colors::new(&AppConfig::default(), true))
        };
        // Zero is at the bottom, and a value above the maximum stays inside.
        let full = draw(&[at(50_000, 0.0), at(55_000, 50.0), at(60_000, 250.0)]);
        assert!(full.contains("<path d='M500 222l50 -109 50 -109 ' stroke='#123456'"), "{full}");
        assert!(full.contains("<path d='M500 222l50 -109 50 -109 V226H500Z' fill='#123456'"), "{full}");
        // The newest value is always at the right edge.
        assert!(draw(&[at(50_000, 0.0), at(60_000, 0.0)]).contains("M500 222l100 0 "));
        // Without readings for a while there is a gap, also in the area below the line.
        let gap = draw(&[at(0, 0.0), at(5_000, 0.0), at(50_000, 0.0), at(60_000, 0.0)]);
        assert!(gap.contains("<path d='M0 222l50 0 M500 222l100 0 ' stroke='#123456'"), "{gap}");
        assert!(gap.contains("<path d='M0 222l50 0 V226H0ZM500 222l100 0 V226H500Z' fill='#123456'"), "{gap}");
        // The background is the same color, but mostly transparent.
        assert_eq!(plate("#123456"), "#20123456");
        // A single value makes no line.
        assert!(draw(&[at(0, 0.0)]).contains("<path d='' stroke='#123456'"));
    }

    #[test]
    fn test_base64() {
        for (text, code) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("\u{ff}", "w78=")] {
            assert_eq!(base64(text.as_bytes()), code);
        }
    }
}
