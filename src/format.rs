use crate::config::{NetUnit, TempUnit};
use crate::model::MetricStats;

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;
    let b = bytes as f64;
    if b >= TB {
        format!("{:.2} TB", b / TB)
    } else if b >= GB {
        if b >= 100.0 * GB {
            format!("{:.0} GB", b / GB)
        } else {
            format!("{:.1} GB", b / GB)
        }
    } else if b >= MB {
        if b >= 100.0 * MB {
            format!("{:.0} MB", b / MB)
        } else {
            format!("{:.1} MB", b / MB)
        }
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{} B", bytes)
    }
}

pub fn format_bytes_gb(bytes: u64) -> String {
    format!("{:.1}", (bytes as f64) / (1024.0 * 1024.0 * 1024.0))
}

pub fn format_rate_bytes(bps: f64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let v = bps.max(0.0);
    if v >= GB {
        format!("{:.2} GB/s", v / GB)
    } else if v >= MB {
        if v >= 100.0 * MB {
            format!("{:.0} MB/s", v / MB)
        } else {
            format!("{:.1} MB/s", v / MB)
        }
    } else if v >= KB {
        format!("{:.0} KB/s", v / KB)
    } else {
        format!("{:.0} B/s", v)
    }
}

pub fn format_net_rate(bytes_per_sec: f64, unit: NetUnit) -> String {
    let v = bytes_per_sec.max(0.0);
    match unit {
        NetUnit::AutoBits => {
            let bits = v * 8.0;
            if bits >= 1_000_000_000.0 {
                format!("{:.2} Gbps", bits / 1_000_000_000.0)
            } else if bits >= 1_000_000.0 {
                format!("{:.1} Mbps", bits / 1_000_000.0)
            } else {
                format!("{:.1} Kbps", bits / 1_000.0)
            }
        }
        NetUnit::AutoBytes => format_rate_bytes(v),
        NetUnit::Mbps => format!("{:.1} Mbps", (v * 8.0) / 1_000_000.0),
        NetUnit::MBps => format!("{:.2} MB/s", v / (1024.0 * 1024.0)),
    }
}

pub fn format_net_compact(bytes_per_sec: f64, unit: NetUnit) -> String {
    let v = bytes_per_sec.max(0.0);
    match unit {
        NetUnit::AutoBits | NetUnit::Mbps => {
            let bits = v * 8.0;
            if bits >= 1_000_000_000.0 {
                format!("{:.1}G", bits / 1_000_000_000.0)
            } else if bits >= 1_000_000.0 {
                format!("{:.0}M", bits / 1_000_000.0)
            } else if bits >= 1_000.0 {
                format!("{:.0}K", bits / 1_000.0)
            } else {
                "0".to_string()
            }
        }
        NetUnit::AutoBytes | NetUnit::MBps => {
            if v >= 1024.0 * 1024.0 * 1024.0 {
                format!("{:.1}G", v / (1024.0 * 1024.0 * 1024.0))
            } else if v >= 1024.0 * 1024.0 {
                format!("{:.1}M", v / (1024.0 * 1024.0))
            } else if v >= 1024.0 {
                format!("{:.0}K", v / 1024.0)
            } else {
                "0".to_string()
            }
        }
    }
}

pub fn format_temp(celsius: f32, unit: TempUnit) -> String {
    match unit {
        TempUnit::Celsius => format!("{:.0}°C", celsius),
        TempUnit::Fahrenheit => format!("{:.0}°F", celsius * 9.0 / 5.0 + 32.0),
    }
}

pub fn format_temp_value(celsius: f32, unit: TempUnit) -> f32 {
    match unit {
        TempUnit::Celsius => celsius,
        TempUnit::Fahrenheit => celsius * 9.0 / 5.0 + 32.0,
    }
}

#[allow(dead_code)]
pub fn format_ghz(ghz: f32) -> String {
    format!("{:.2} GHz", ghz)
}

pub fn format_uptime(secs: u64) -> String {
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let mins = (secs % 3_600) / 60;
    let s = secs % 60;
    format!("{}:{:02}:{:02}:{:02}", days, hours, mins, s)
}

pub fn format_time_hhmmss(unix_ms: u64) -> String {
    let total_sec = (unix_ms / 1000) as i64;
    // Convert UTC to local clock offset via Win32 or simple display fallback.
    let local_sec = total_sec + local_utc_offset_secs();
    let day_sec = ((local_sec % 86_400) + 86_400) % 86_400;
    let h = day_sec / 3600;
    let m = (day_sec % 3600) / 60;
    let s = day_sec % 60;
    format!("{:02}:{:02}:{:02}", h, m, s)
}

pub fn format_time_hhmm(unix_ms: u64) -> String {
    let total_sec = (unix_ms / 1000) as i64;
    let local_sec = total_sec + local_utc_offset_secs();
    let day_sec = ((local_sec % 86_400) + 86_400) % 86_400;
    let h = day_sec / 3600;
    let m = (day_sec % 3600) / 60;
    format!("{:02}:{:02}", h, m)
}

pub fn format_date_short(unix_ms: u64) -> String {
    let local_sec = (unix_ms / 1000) as i64 + local_utc_offset_secs();
    let days = local_sec.div_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let day_sec = local_sec.rem_euclid(86_400);
    let h = day_sec / 3600;
    let min = (day_sec % 3600) / 60;
    format!("{:04}-{:02}-{:02} {:02}:{:02}", y, m, d, h, min)
}

pub fn format_iso_utc(unix_ms: u64) -> String {
    let sec = (unix_ms / 1000) as i64;
    let days = sec.div_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let day_sec = sec.rem_euclid(86_400);
    let h = day_sec / 3600;
    let min = (day_sec % 3600) / 60;
    let s = day_sec % 60;
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", y, m, d, h, min, s)
}

pub fn format_link_speed(bps: u64) -> String {
    if bps >= 1_000_000_000 {
        let g = bps as f64 / 1_000_000_000.0;
        if (g - g.round()).abs() < 0.05 {
            format!("{:.0} Gbps", g)
        } else {
            format!("{:.1} Gbps", g)
        }
    } else if bps >= 1_000_000 {
        format!("{:.0} Mbps", bps as f64 / 1_000_000.0)
    } else if bps >= 1_000 {
        format!("{:.0} Kbps", bps as f64 / 1_000.0)
    } else {
        format!("{} bps", bps)
    }
}

pub fn format_cache_kb(kb: u32) -> String {
    if kb >= 1024 {
        let mb = kb as f32 / 1024.0;
        if mb >= 100.0 {
            format!("{:.0} MB", mb)
        } else {
            format!("{:.1} MB", mb)
        }
    } else {
        format!("{} KB", kb)
    }
}

pub fn compute_stats(values: &[f64]) -> MetricStats {
    if values.is_empty() {
        return MetricStats::default();
    }
    let cur = *values.last().unwrap_or(&0.0);
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    let mut sum = 0.0;
    for &v in values {
        if v < min {
            min = v;
        }
        if v > max {
            max = v;
        }
        sum += v;
    }
    let avg = sum / (values.len() as f64);
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((sorted.len() - 1) as f64 * 0.95).round() as usize;
    let p95 = sorted[idx.min(sorted.len() - 1)];
    MetricStats {
        cur,
        min,
        avg,
        max,
        p95,
    }
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m as u32, d as u32)
}

#[cfg(windows)]
fn local_utc_offset_secs() -> i64 {
    use std::sync::OnceLock;
    static OFFSET: OnceLock<i64> = OnceLock::new();
    *OFFSET.get_or_init(|| unsafe {
        use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
        let mut tzi = TIME_ZONE_INFORMATION::default();
        let state = GetTimeZoneInformation(&mut tzi);
        let bias = match state {
            2 => tzi.Bias + tzi.DaylightBias,
            1 => tzi.Bias + tzi.StandardBias,
            _ => tzi.Bias,
        };
        -(bias as i64) * 60
    })
}

#[cfg(not(windows))]
fn local_utc_offset_secs() -> i64 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_bytes() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2 KB");
        assert_eq!(format_bytes(1024 * 1024 * 12), "12.0 MB");
        assert_eq!(format_bytes(1024 * 1024 * 1024 * 25), "25.0 GB");
    }

    #[test]
    fn test_format_net() {
        assert_eq!(format_net_rate(125_000.0, NetUnit::AutoBits), "1.0 Mbps");
        assert_eq!(format_net_rate(1024.0 * 1024.0 * 2.0, NetUnit::AutoBytes), "2.0 MB/s");
        assert_eq!(format_net_rate(125_000_000.0, NetUnit::AutoBits), "1.00 Gbps");
    }

    #[test]
    fn test_format_temp_and_uptime() {
        assert_eq!(format_temp(37.0, TempUnit::Celsius), "37°C");
        assert_eq!(format_temp(100.0, TempUnit::Fahrenheit), "212°F");
        assert_eq!(format_uptime(86400 + 3661), "1:01:01:01");
    }

    #[test]
    fn test_compute_stats() {
        let vals: Vec<f64> = (1..=100).map(|v| v as f64).collect();
        let s = compute_stats(&vals);
        assert_eq!(s.cur, 100.0);
        assert_eq!(s.min, 1.0);
        assert_eq!(s.max, 100.0);
        assert!((s.avg - 50.5).abs() < 0.01);
        assert!((s.p95 - 95.0).abs() < 1.0);
    }
}
