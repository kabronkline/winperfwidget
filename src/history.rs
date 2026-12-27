use crate::config::AlertsConfig;
use crate::format::{compute_stats, format_iso_utc};
use crate::model::{
    HistoryPoint, HistoryQueryResult, HistoryRange, SpikeEvent, SpikeSeverity, TelemetrySample,
};
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const RAW_WINDOW_MS: u64 = 60 * 60_000; // 1h @ 1s on disk
const MEDIUM_WINDOW_MS: u64 = 24 * 60 * 60_000; // 24h @ 10s on disk
const LONG_WINDOW_DAYS: u64 = 7; // 7d @ 60s on disk
/// Most points a query returns. Charts are about this many pixels wide, and every merged point
/// keeps the minimum and maximum of the rows behind it.
const MAX_QUERY_POINTS: u64 = 1_200;
const SPIKE_CAP: usize = 500;
const SPIKE_MEM_CAP: usize = 64;
pub const SPIKE_COOLDOWN_MS: u64 = 30_000;

struct BucketAgg {
    bucket_start_ms: u64,
    count: u32,
    cpu_sum: f64,
    cpu_min: f32,
    cpu_max: f32,
    cpu_kernel_sum: f64,
    cpu_int_sum: f64,
    cpu_dpc_sum: f64,
    cpu_ghz_sum: f64,
    cpu_power_sum: f64,
    cpu_power_cnt: u32,
    cores_sum: Vec<f64>,
    mem_sum: f64,
    mem_min: f32,
    mem_max: f32,
    mem_used_sum: f64,
    mem_commit_sum: f64,
    mem_cached_sum: f64,
    gpu_sum: f64,
    gpu_min: f32,
    gpu_max: f32,
    gpu_mc_sum: f64,
    gpu_temp_sum: f64,
    gpu_temp_cnt: u32,
    gpu_power_sum: f64,
    gpu_power_cnt: u32,
    gpu_vram_sum: f64,
    gpu_core_mhz_sum: f64,
    gpu_core_mhz_cnt: u32,
    gpu_mem_mhz_sum: f64,
    gpu_mem_mhz_cnt: u32,
    gpu_fan_sum: f64,
    gpu_fan_cnt: u32,
    gpu_fan_rpm_sum: f64,
    gpu_fan_rpm_cnt: u32,
    gpu_d3d_sum: f64,
    gpu_copy_sum: f64,
    gpu_vdec_sum: f64,
    gpu_venc_sum: f64,
    gpu_comp_sum: f64,
    disk_active: Vec<(u32, f64)>,
    disk_read: Vec<(u32, f64)>,
    disk_write: Vec<(u32, f64)>,
    disk_iops: Vec<(u32, f64)>,
    disk_resp: Vec<(u32, f64)>,
    net_recv_sum: f64,
    net_send_sum: f64,
    net_pkts_sum: f64,
    net_adapters: Vec<(String, f64, f64)>,
}

/// Adds to the entry for `key`. A PC has a handful of disks, so a linear scan beats hashing.
fn add(sums: &mut Vec<(u32, f64)>, key: u32, v: f64) {
    match sums.iter_mut().find(|(k, _)| *k == key) {
        Some((_, sum)) => *sum += v,
        None => sums.push((key, v)),
    }
}

impl BucketAgg {
    fn new(bucket_start_ms: u64) -> Self {
        Self {
            bucket_start_ms,
            count: 0,
            cpu_sum: 0.0,
            cpu_min: f32::INFINITY,
            cpu_max: f32::NEG_INFINITY,
            cpu_kernel_sum: 0.0,
            cpu_int_sum: 0.0,
            cpu_dpc_sum: 0.0,
            cpu_ghz_sum: 0.0,
            cpu_power_sum: 0.0,
            cpu_power_cnt: 0,
            cores_sum: Vec::new(),
            mem_sum: 0.0,
            mem_min: f32::INFINITY,
            mem_max: f32::NEG_INFINITY,
            mem_used_sum: 0.0,
            mem_commit_sum: 0.0,
            mem_cached_sum: 0.0,
            gpu_sum: 0.0,
            gpu_min: f32::INFINITY,
            gpu_max: f32::NEG_INFINITY,
            gpu_mc_sum: 0.0,
            gpu_temp_sum: 0.0,
            gpu_temp_cnt: 0,
            gpu_power_sum: 0.0,
            gpu_power_cnt: 0,
            gpu_vram_sum: 0.0,
            gpu_core_mhz_sum: 0.0,
            gpu_core_mhz_cnt: 0,
            gpu_mem_mhz_sum: 0.0,
            gpu_mem_mhz_cnt: 0,
            gpu_fan_sum: 0.0,
            gpu_fan_cnt: 0,
            gpu_fan_rpm_sum: 0.0,
            gpu_fan_rpm_cnt: 0,
            gpu_d3d_sum: 0.0,
            gpu_copy_sum: 0.0,
            gpu_vdec_sum: 0.0,
            gpu_venc_sum: 0.0,
            gpu_comp_sum: 0.0,
            disk_active: Vec::new(),
            disk_read: Vec::new(),
            disk_write: Vec::new(),
            disk_iops: Vec::new(),
            disk_resp: Vec::new(),
            net_recv_sum: 0.0,
            net_send_sum: 0.0,
            net_pkts_sum: 0.0,
            net_adapters: Vec::new(),
        }
    }

    fn push(&mut self, p: &HistoryPoint) {
        self.count += 1;
        self.cpu_sum += p.cpu_pct as f64;
        self.cpu_min = self.cpu_min.min(p.cpu_min);
        self.cpu_max = self.cpu_max.max(p.cpu_max);
        self.cpu_kernel_sum += p.cpu_kernel_pct as f64;
        self.cpu_int_sum += p.cpu_int_pct as f64;
        self.cpu_dpc_sum += p.cpu_dpc_pct as f64;
        self.cpu_ghz_sum += p.cpu_ghz as f64;
        if let Some(w) = p.cpu_power_w {
            self.cpu_power_sum += w as f64;
            self.cpu_power_cnt += 1;
        }

        if self.cores_sum.len() < p.cores_pct.len() {
            self.cores_sum.resize(p.cores_pct.len(), 0.0);
        }
        for (i, &v) in p.cores_pct.iter().enumerate() {
            self.cores_sum[i] += v as f64;
        }

        self.mem_sum += p.mem_pct as f64;
        self.mem_min = self.mem_min.min(p.mem_min);
        self.mem_max = self.mem_max.max(p.mem_max);
        self.mem_used_sum += p.mem_used_bytes as f64;
        self.mem_commit_sum += p.mem_commit_bytes as f64;
        self.mem_cached_sum += p.mem_cached_bytes as f64;

        self.gpu_sum += p.gpu_pct as f64;
        self.gpu_min = self.gpu_min.min(p.gpu_min);
        self.gpu_max = self.gpu_max.max(p.gpu_max);
        self.gpu_mc_sum += p.gpu_mem_ctrl_pct as f64;
        if let Some(t) = p.gpu_temp_c {
            self.gpu_temp_sum += t as f64;
            self.gpu_temp_cnt += 1;
        }
        if let Some(w) = p.gpu_power_w {
            self.gpu_power_sum += w as f64;
            self.gpu_power_cnt += 1;
        }
        self.gpu_vram_sum += p.gpu_vram_bytes as f64;
        if let Some(m) = p.gpu_core_mhz {
            self.gpu_core_mhz_sum += m as f64;
            self.gpu_core_mhz_cnt += 1;
        }
        if let Some(m) = p.gpu_mem_mhz {
            self.gpu_mem_mhz_sum += m as f64;
            self.gpu_mem_mhz_cnt += 1;
        }
        if let Some(f) = p.gpu_fan_pct {
            self.gpu_fan_sum += f as f64;
            self.gpu_fan_cnt += 1;
        }
        if let Some(rpm) = p.gpu_fan_rpm {
            self.gpu_fan_rpm_sum += rpm as f64;
            self.gpu_fan_rpm_cnt += 1;
        }
        self.gpu_d3d_sum += p.gpu_d3d_pct as f64;
        self.gpu_copy_sum += p.gpu_copy_pct as f64;
        self.gpu_vdec_sum += p.gpu_vdec_pct as f64;
        self.gpu_venc_sum += p.gpu_venc_pct as f64;
        self.gpu_comp_sum += p.gpu_compute_pct as f64;

        for &(idx, v) in &p.disk_active_pct {
            add(&mut self.disk_active, idx, v as f64);
        }
        for &(idx, v) in &p.disk_read_bps {
            add(&mut self.disk_read, idx, v);
        }
        for &(idx, v) in &p.disk_write_bps {
            add(&mut self.disk_write, idx, v);
        }
        for &(idx, v) in &p.disk_iops {
            add(&mut self.disk_iops, idx, v);
        }
        for &(idx, v) in &p.disk_resp_ms {
            add(&mut self.disk_resp, idx, v as f64);
        }
        self.net_recv_sum += p.net_recv_bps;
        self.net_send_sum += p.net_send_bps;
        self.net_pkts_sum += p.net_packets_ps;
        for (id, r, s) in &p.net_adapters {
            match self.net_adapters.iter_mut().find(|(k, _, _)| k == id) {
                Some(e) => {
                    e.1 += r;
                    e.2 += s;
                }
                None => self.net_adapters.push((id.clone(), *r, *s)),
            }
        }
    }

    fn finalize(self) -> HistoryPoint {
        let c = self.count.max(1) as f64;
        let mut disk_active_pct: Vec<(u32, f32)> = self
            .disk_active
            .into_iter()
            .map(|(k, v)| (k, (v / c) as f32))
            .collect();
        disk_active_pct.sort_by_key(|(k, _)| *k);
        let mut disk_read_bps: Vec<(u32, f64)> =
            self.disk_read.into_iter().map(|(k, v)| (k, v / c)).collect();
        disk_read_bps.sort_by_key(|(k, _)| *k);
        let mut disk_write_bps: Vec<(u32, f64)> =
            self.disk_write.into_iter().map(|(k, v)| (k, v / c)).collect();
        disk_write_bps.sort_by_key(|(k, _)| *k);
        let mut disk_iops: Vec<(u32, f64)> =
            self.disk_iops.into_iter().map(|(k, v)| (k, v / c)).collect();
        disk_iops.sort_by_key(|(k, _)| *k);
        let mut disk_resp_ms: Vec<(u32, f32)> = self
            .disk_resp
            .into_iter()
            .map(|(k, v)| (k, (v / c) as f32))
            .collect();
        disk_resp_ms.sort_by_key(|(k, _)| *k);
        let mut net_adapters: Vec<(String, f64, f64)> = self
            .net_adapters
            .into_iter()
            .map(|(id, r, s)| (id, r / c, s / c))
            .collect();
        net_adapters.sort_by(|a, b| a.0.cmp(&b.0));

        HistoryPoint {
            ts: self.bucket_start_ms,
            samples: self.count,
            cpu_pct: (self.cpu_sum / c) as f32,
            cpu_min: if self.cpu_min.is_finite() { self.cpu_min } else { 0.0 },
            cpu_max: if self.cpu_max.is_finite() { self.cpu_max } else { 0.0 },
            cpu_kernel_pct: (self.cpu_kernel_sum / c) as f32,
            cpu_int_pct: (self.cpu_int_sum / c) as f32,
            cpu_dpc_pct: (self.cpu_dpc_sum / c) as f32,
            cpu_ghz: (self.cpu_ghz_sum / c) as f32,
            cpu_power_w: if self.cpu_power_cnt > 0 {
                Some((self.cpu_power_sum / self.cpu_power_cnt as f64) as f32)
            } else {
                None
            },
            cores_pct: self.cores_sum.into_iter().map(|v| (v / c) as f32).collect(),
            mem_pct: (self.mem_sum / c) as f32,
            mem_min: if self.mem_min.is_finite() { self.mem_min } else { 0.0 },
            mem_max: if self.mem_max.is_finite() { self.mem_max } else { 0.0 },
            mem_used_bytes: (self.mem_used_sum / c) as u64,
            mem_commit_bytes: (self.mem_commit_sum / c) as u64,
            mem_cached_bytes: (self.mem_cached_sum / c) as u64,
            gpu_pct: (self.gpu_sum / c) as f32,
            gpu_min: if self.gpu_min.is_finite() { self.gpu_min } else { 0.0 },
            gpu_max: if self.gpu_max.is_finite() { self.gpu_max } else { 0.0 },
            gpu_mem_ctrl_pct: (self.gpu_mc_sum / c) as f32,
            gpu_temp_c: if self.gpu_temp_cnt > 0 {
                Some((self.gpu_temp_sum / self.gpu_temp_cnt as f64) as f32)
            } else {
                None
            },
            gpu_power_w: if self.gpu_power_cnt > 0 {
                Some((self.gpu_power_sum / self.gpu_power_cnt as f64) as f32)
            } else {
                None
            },
            gpu_vram_bytes: (self.gpu_vram_sum / c) as u64,
            gpu_core_mhz: if self.gpu_core_mhz_cnt > 0 {
                Some((self.gpu_core_mhz_sum / self.gpu_core_mhz_cnt as f64) as u32)
            } else {
                None
            },
            gpu_mem_mhz: if self.gpu_mem_mhz_cnt > 0 {
                Some((self.gpu_mem_mhz_sum / self.gpu_mem_mhz_cnt as f64) as u32)
            } else {
                None
            },
            gpu_fan_pct: if self.gpu_fan_cnt > 0 {
                Some((self.gpu_fan_sum / self.gpu_fan_cnt as f64) as f32)
            } else {
                None
            },
            gpu_fan_rpm: if self.gpu_fan_rpm_cnt > 0 {
                Some((self.gpu_fan_rpm_sum / self.gpu_fan_rpm_cnt as f64) as u32)
            } else {
                None
            },
            gpu_d3d_pct: (self.gpu_d3d_sum / c) as f32,
            gpu_copy_pct: (self.gpu_copy_sum / c) as f32,
            gpu_vdec_pct: (self.gpu_vdec_sum / c) as f32,
            gpu_venc_pct: (self.gpu_venc_sum / c) as f32,
            gpu_compute_pct: (self.gpu_comp_sum / c) as f32,
            disk_active_pct,
            disk_read_bps,
            disk_write_bps,
            disk_iops,
            disk_resp_ms,
            net_recv_bps: self.net_recv_sum / c,
            net_send_bps: self.net_send_sum / c,
            net_packets_ps: self.net_pkts_sum / c,
            net_adapters,
        }
    }
}

pub struct HistoryStore {
    dir: PathBuf,
    /// No points are kept in RAM. Queries seek to the rows they need, and the newest ones are
    /// still in the Windows file cache, so even the 1m view reads in well under a millisecond.
    raw_tier: Tier,
    medium_tier: Tier,
    long_tier: Tier,
    spikes: VecDeque<SpikeEvent>,
    cur_medium: Option<BucketAgg>,
    cur_long: Option<BucketAgg>,
    last_spike_ts: HashMap<String, u64>,
    next_spike_id: u64,
    json_scratch: Vec<u8>,
    last_ts: Option<u64>,
}

impl HistoryStore {
    pub fn new(base_dir: &Path, retention_days: u32) -> Self {
        let dir = base_dir.join("history");
        let _ = fs::create_dir_all(&dir);
        let cutoff = crate::model::now_unix_ms()
            .saturating_sub((retention_days.max(1) as u64) * 24 * 60 * 60 * 1000);

        let raw_tier = Tier::open(&dir, "raw_checkpoint", RAW_WINDOW_MS);
        let medium_tier = Tier::open(&dir, "medium", MEDIUM_WINDOW_MS);
        let long_days = LONG_WINDOW_DAYS.min(retention_days.max(1) as u64);
        let long_tier = Tier::open(&dir, "long", long_days * 24 * 60 * 60_000);

        let mut spikes_all = load_jsonl::<SpikeEvent>(&dir.join("spikes.jsonl"), SPIKE_CAP, cutoff);
        let next_spike_id = spikes_all.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        let _ = rewrite_jsonl(&dir.join("spikes.jsonl"), &spikes_all);
        while spikes_all.len() > SPIKE_MEM_CAP {
            spikes_all.pop_front();
        }
        // Popping leaves the full-size ring buffer allocated.
        spikes_all.shrink_to_fit();

        Self {
            dir,
            raw_tier,
            medium_tier,
            long_tier,
            spikes: spikes_all,
            cur_medium: None,
            cur_long: None,
            last_spike_ts: HashMap::new(),
            next_spike_id,
            json_scratch: Vec::with_capacity(2_048),
            last_ts: None,
        }
    }

    pub fn push(&mut self, sample: &TelemetrySample, alerts: &AlertsConfig) {
        let pt = HistoryPoint::from_sample(sample);
        self.raw_tier.append(&pt, &mut self.json_scratch);

        // 10s and 60s buckets go straight to disk when they close
        roll(&mut self.cur_medium, &mut self.medium_tier, &pt, 10_000, &mut self.json_scratch);
        roll(&mut self.cur_long, &mut self.long_tier, &pt, 60_000, &mut self.json_scratch);

        self.last_ts = Some(pt.ts);

        self.detect_spikes(sample, alerts);
    }

    pub fn clear(&mut self) {
        self.last_ts = None;
        self.spikes.clear();
        self.cur_medium = None;
        self.cur_long = None;
        self.last_spike_ts.clear();
        for tier in [&mut self.raw_tier, &mut self.medium_tier, &mut self.long_tier] {
            tier.clear();
        }
        let _ = fs::remove_file(self.dir.join("spikes.jsonl"));
    }

    fn detect_spikes(&mut self, sample: &TelemetrySample, alerts: &AlertsConfig) {
        let top_proc = sample
            .top_processes
            .first()
            .map(|p| (p.name.clone(), p.pid))
            .unwrap_or_else(|| ("System".to_string(), 0));

        let mut check = |key: &str,
                         subsystem: &str,
                         label: &str,
                         val: f32,
                         enabled: bool,
                         warn: f32,
                         crit: f32| {
            if !enabled {
                return;
            }
            let (sev, thresh) = if val >= crit {
                (SpikeSeverity::Critical, crit)
            } else if val >= warn {
                (SpikeSeverity::Warning, warn)
            } else {
                return;
            };
            if let Some(&prev_ts) = self.last_spike_ts.get(key) {
                if sample.ts.saturating_sub(prev_ts) < SPIKE_COOLDOWN_MS {
                    return;
                }
            }
            self.last_spike_ts.insert(key.to_string(), sample.ts);
            let ev = SpikeEvent {
                id: self.next_spike_id,
                ts: sample.ts,
                subsystem: subsystem.to_string(),
                metric: key.to_string(),
                label: label.to_string(),
                value: val,
                threshold: thresh,
                severity: sev,
                top_process: top_proc.0.clone(),
                top_pid: top_proc.1,
            };
            self.next_spike_id += 1;
            append_jsonl(&self.dir.join("spikes.jsonl"), &ev);
            self.spikes.push_back(ev);
            while self.spikes.len() > SPIKE_MEM_CAP {
                self.spikes.pop_front();
            }
        };

        check(
            "cpu_pct",
            "CPU",
            "CPU Utilization",
            sample.cpu.total_pct,
            alerts.cpu_pct.enabled,
            alerts.cpu_pct.warning,
            alerts.cpu_pct.critical,
        );
        check(
            "mem_pct",
            "Memory",
            "Memory Usage",
            sample.memory.used_pct,
            alerts.mem_pct.enabled,
            alerts.mem_pct.warning,
            alerts.mem_pct.critical,
        );
        if let Some(g) = sample.gpus.first() {
            check(
                "gpu_pct",
                "GPU",
                "GPU Utilization",
                g.util_pct,
                alerts.gpu_pct.enabled,
                alerts.gpu_pct.warning,
                alerts.gpu_pct.critical,
            );
            if let Some(t) = g.temp_c {
                check(
                    "gpu_temp_c",
                    "GPU",
                    "GPU Temperature",
                    t,
                    alerts.gpu_temp_c.enabled,
                    alerts.gpu_temp_c.warning,
                    alerts.gpu_temp_c.critical,
                );
            }
        }
        for d in &sample.disks {
            let key = format!("disk_{}_pct", d.index);
            let label = format!("Disk {} Active", d.index);
            check(
                &key,
                "Disk",
                &label,
                d.active_pct,
                alerts.disk_pct.enabled,
                alerts.disk_pct.warning,
                alerts.disk_pct.critical,
            );
        }
    }

    /// Rows for a chart, merged down to at most `MAX_QUERY_POINTS`.
    pub fn query(&self, range: HistoryRange, from_ts: Option<u64>, to_ts: Option<u64>) -> HistoryQueryResult {
        self.collect(range, from_ts, to_ts, MAX_QUERY_POINTS)
    }

    fn collect(
        &self,
        range: HistoryRange,
        from_ts: Option<u64>,
        to_ts: Option<u64>,
        max_points: u64,
    ) -> HistoryQueryResult {
        let now = self.last_ts.unwrap_or_else(crate::model::now_unix_ms);
        let to = to_ts.unwrap_or(now);
        let from = from_ts.unwrap_or_else(|| to.saturating_sub(range.duration_ms()));
        let span = to.saturating_sub(from);

        let mut c = Collector::new(from, to, max_points);
        let tier = if span <= 65 * 60_000 {
            self.raw_tier.read_range(from, to, |p| c.push(p));
            "raw"
        } else {
            let (name, tiers): (_, &[&Tier]) = if span <= 25 * 60 * 60_000 {
                ("medium", &[&self.medium_tier, &self.raw_tier])
            } else {
                ("long", &[&self.long_tier, &self.medium_tier, &self.raw_tier])
            };
            for t in tiers {
                c = Collector::new(from, to, max_points);
                t.read_range(from, to, |p| c.push(p));
                if c.rows >= 3 {
                    break;
                }
            }
            name
        };
        let mut disk_stats: Vec<_> = c.disks.iter().map(|(idx, vals)| (*idx, compute_stats(vals))).collect();
        disk_stats.sort_by_key(|(idx, _)| *idx);

        let oldest_spike_ts = self.spikes.front().map(|s| s.ts).unwrap_or(u64::MAX);
        let spikes: Vec<SpikeEvent> = if from >= oldest_spike_ts {
            self.spikes
                .iter()
                .filter(|s| s.ts >= from && s.ts <= to)
                .cloned()
                .collect()
        } else {
            load_jsonl::<SpikeEvent>(&self.dir.join("spikes.jsonl"), SPIKE_CAP, from)
                .into_iter()
                .filter(|s| s.ts >= from && s.ts <= to)
                .collect()
        };

        HistoryQueryResult {
            range,
            tier: tier.to_string(),
            from_ts: from,
            to_ts: to,
            spikes,
            cpu_stats: compute_stats(&c.cpu),
            mem_stats: compute_stats(&c.mem),
            gpu_stats: compute_stats(&c.gpu),
            gpu_temp_stats: compute_stats(&c.temp),
            net_recv_stats: compute_stats(&c.recv),
            net_send_stats: compute_stats(&c.send),
            points: c.finish(),
            disk_stats,
        }
    }

    pub fn recent_spikes(&self, limit: usize) -> Vec<SpikeEvent> {
        self.spikes.iter().rev().take(limit).cloned().collect()
    }

    pub fn export_csv(&self, range: HistoryRange, from_ts: Option<u64>, to_ts: Option<u64>) -> String {
        // Exports keep every stored row.
        let q = self.collect(range, from_ts, to_ts, u64::MAX);
        let mut out = String::with_capacity(q.points.len() * 120 + 200);
        out.push_str(
            "timestamp_iso,ts_ms,cpu_pct,cpu_kernel_pct,cpu_ghz,cpu_power_w,mem_pct,mem_used_bytes,gpu_pct,gpu_temp_c,gpu_power_w,gpu_fan_rpm,gpu_vram_bytes,net_recv_bps,net_send_bps\n",
        );
        for p in &q.points {
            out.push_str(&format!(
                "{},{},{:.2},{:.2},{:.2},{},{:.2},{},{:.2},{},{},{},{},{:.0},{:.0}\n",
                format_iso_utc(p.ts),
                p.ts,
                p.cpu_pct,
                p.cpu_kernel_pct,
                p.cpu_ghz,
                p.cpu_power_w.map(|w| format!("{:.1}", w)).unwrap_or_default(),
                p.mem_pct,
                p.mem_used_bytes,
                p.gpu_pct,
                p.gpu_temp_c.map(|t| format!("{:.1}", t)).unwrap_or_default(),
                p.gpu_power_w.map(|w| format!("{:.1}", w)).unwrap_or_default(),
                p.gpu_fan_rpm.map(|r| r.to_string()).unwrap_or_default(),
                p.gpu_vram_bytes,
                p.net_recv_bps,
                p.net_send_bps
            ));
        }
        out
    }

    pub fn export_json(&self, range: HistoryRange, from_ts: Option<u64>, to_ts: Option<u64>) -> String {
        // Exports keep every stored row.
        let q = self.collect(range, from_ts, to_ts, u64::MAX);
        serde_json::to_string_pretty(&q).unwrap_or_else(|_| "{}".to_string())
    }
}

/// Closes `slot` into `tier` when `p` starts a new bucket, then adds `p` to the open one.
fn roll(slot: &mut Option<BucketAgg>, tier: &mut Tier, p: &HistoryPoint, width_ms: u64, scratch: &mut Vec<u8>) {
    let start = (p.ts / width_ms) * width_ms;
    if slot.as_ref().is_some_and(|b| b.bucket_start_ms != start) {
        if let Some(done) = slot.take() {
            tier.append(&done.finalize(), scratch);
        }
    }
    slot.get_or_insert_with(|| BucketAgg::new(start)).push(p);
}

/// Gathers query rows: statistics over every row, points merged down to about `max_points`.
struct Collector {
    bucket_ms: u64,
    open: Option<BucketAgg>,
    points: Vec<HistoryPoint>,
    rows: usize,
    cpu: Vec<f64>,
    mem: Vec<f64>,
    gpu: Vec<f64>,
    temp: Vec<f64>,
    recv: Vec<f64>,
    send: Vec<f64>,
    disks: Vec<(u32, Vec<f64>)>,
}

impl Collector {
    fn new(from: u64, to: u64, max_points: u64) -> Self {
        Self {
            bucket_ms: to.saturating_sub(from) / max_points,
            open: None,
            points: Vec::new(),
            rows: 0,
            cpu: Vec::new(),
            mem: Vec::new(),
            gpu: Vec::new(),
            temp: Vec::new(),
            recv: Vec::new(),
            send: Vec::new(),
            disks: Vec::new(),
        }
    }

    fn push(&mut self, p: HistoryPoint) {
        self.rows += 1;
        self.cpu.push(p.cpu_pct as f64);
        self.mem.push(p.mem_pct as f64);
        self.gpu.push(p.gpu_pct as f64);
        self.temp.extend(p.gpu_temp_c.map(|t| t as f64));
        self.recv.push(p.net_recv_bps);
        self.send.push(p.net_send_bps);
        for &(idx, v) in &p.disk_active_pct {
            match self.disks.iter_mut().find(|(k, _)| *k == idx) {
                Some((_, vals)) => vals.push(v as f64),
                None => self.disks.push((idx, vec![v as f64])),
            }
        }
        // Rows already as sparse as the target resolution pass through untouched.
        if self.bucket_ms <= 1_000 {
            self.points.push(p);
            return;
        }
        let start = (p.ts / self.bucket_ms) * self.bucket_ms;
        if self.open.as_ref().is_some_and(|b| b.bucket_start_ms != start) {
            self.points.extend(self.open.take().map(BucketAgg::finalize));
        }
        self.open.get_or_insert_with(|| BucketAgg::new(start)).push(&p);
    }

    fn finish(mut self) -> Vec<HistoryPoint> {
        self.points.extend(self.open.take().map(BucketAgg::finalize));
        self.points
    }
}

/// One append-only JSONL tier: the segment being written plus the one before it.
///
/// Rotating by rename keeps at least one full window on disk, and never more than two, without
/// parsing or rewriting a single row.
struct Tier {
    cur: PathBuf,
    prev: PathBuf,
    file: Option<File>,
    /// Timestamp of the first row in `cur`; 0 while it is empty.
    first_ts: u64,
    window_ms: u64,
}

impl Tier {
    fn open(dir: &Path, name: &str, window_ms: u64) -> Self {
        let cur = dir.join(format!("{name}.jsonl"));
        let first_ts = File::open(&cur).ok().and_then(|f| next_row_ts(&mut BufReader::new(f))).unwrap_or(0);
        Self { prev: dir.join(format!("{name}.prev.jsonl")), cur, file: None, first_ts, window_ms }
    }

    fn append(&mut self, p: &HistoryPoint, scratch: &mut Vec<u8>) {
        scratch.clear();
        if serde_json::to_writer(&mut *scratch, p).is_err() {
            return;
        }
        scratch.push(b'\n');
        // The difference counts both ways, so a clock that was set back cannot stop the rotation.
        if self.first_ts != 0 && p.ts.abs_diff(self.first_ts) >= self.window_ms {
            self.file = None;
            let _ = fs::rename(&self.cur, &self.prev);
            self.first_ts = 0;
        }
        if self.file.is_none() {
            self.file = OpenOptions::new().create(true).append(true).open(&self.cur).ok();
        }
        if let Some(f) = &mut self.file {
            if f.write_all(scratch).is_err() {
                self.file = None;
            } else if self.first_ts == 0 {
                self.first_ts = p.ts;
            }
        }
    }

    fn clear(&mut self) {
        self.file = None;
        self.first_ts = 0;
        let _ = fs::remove_file(&self.cur);
        let _ = fs::remove_file(&self.prev);
    }

    fn read_range(&self, from: u64, to: u64, mut each: impl FnMut(HistoryPoint)) {
        if self.first_ts == 0 || from < self.first_ts {
            read_segment(&self.prev, from, to, &mut each);
        }
        read_segment(&self.cur, from, to, &mut each);
    }
}

/// Timestamp of a row, without parsing the rest: `ts` is always the first key.
fn row_ts(row: &[u8]) -> Option<u64> {
    let digits = row.strip_prefix(b"{\"ts\":")?;
    let end = digits.iter().position(|b| !b.is_ascii_digit())?;
    std::str::from_utf8(&digits[..end]).ok()?.parse().ok()
}

fn next_row_ts(r: &mut impl BufRead) -> Option<u64> {
    let mut line = Vec::new();
    while r.read_until(b'\n', &mut line).ok()? > 0 {
        if let Some(ts) = row_ts(&line) {
            return Some(ts);
        }
        line.clear();
    }
    None
}

fn read_segment(path: &Path, from: u64, to: u64, each: &mut impl FnMut(HistoryPoint)) {
    let Ok(f) = File::open(path) else { return };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut r = BufReader::with_capacity(32 * 1024, f);
    let mut line = Vec::with_capacity(2_048);

    // Rows are in time order, so bisect to just before `from` instead of parsing up to it.
    let (mut lo, mut hi) = (0u64, len);
    while hi - lo > 64 * 1024 {
        let mid = lo + (hi - lo) / 2;
        line.clear();
        let landed = r.seek(SeekFrom::Start(mid)).is_ok() && r.read_until(b'\n', &mut line).is_ok();
        match landed.then(|| next_row_ts(&mut r)).flatten() {
            Some(ts) if ts < from => lo = mid,
            _ => hi = mid,
        }
    }
    if r.seek(SeekFrom::Start(lo)).is_err() {
        return;
    }
    if lo > 0 {
        let _ = r.read_until(b'\n', &mut line);
    }
    loop {
        line.clear();
        if !matches!(r.read_until(b'\n', &mut line), Ok(n) if n > 0) {
            return;
        }
        if row_ts(&line).is_some_and(|ts| ts >= from && ts <= to) {
            if let Ok(p) = serde_json::from_slice(&line) {
                each(p);
            }
        }
    }
}

fn append_jsonl<T: serde::Serialize>(path: &Path, item: &T) {
    if let Ok(line) = serde_json::to_string(item) {
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{}", line);
        }
    }
}

fn rewrite_jsonl<T: serde::Serialize>(path: &Path, items: &VecDeque<T>) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    {
        let mut f = fs::File::create(&tmp)?;
        for item in items {
            if let Ok(line) = serde_json::to_string(item) {
                writeln!(f, "{}", line)?;
            }
        }
    }
    let _ = fs::rename(&tmp, path).or_else(|_| fs::copy(&tmp, path).map(|_| ()));
    let _ = fs::remove_file(&tmp);
    Ok(())
}

trait HasTs {
    fn ts_ms(&self) -> u64;
}
impl HasTs for SpikeEvent {
    fn ts_ms(&self) -> u64 {
        self.ts
    }
}

fn load_jsonl<T: serde::de::DeserializeOwned + HasTs>(
    path: &Path,
    cap: usize,
    cutoff_ts: u64,
) -> VecDeque<T> {
    let mut out = VecDeque::new();
    let Ok(content) = fs::read_to_string(path) else {
        return out;
    };
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(item) = serde_json::from_str::<T>(trimmed) {
            if item.ts_ms() >= cutoff_ts {
                out.push_back(item);
                while out.len() > cap {
                    out.pop_front();
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CpuSample, DiskSample, GpuSample, MemorySample, NetworkSample, ProcessSample};

    fn make_sample(ts: u64, cpu: f32, gpu_temp: f32) -> TelemetrySample {
        TelemetrySample {
            ts,
            cpu: CpuSample {
                total_pct: cpu,
                kernel_pct: cpu * 0.2,
                speed_ghz: 4.5,
                cores_pct: vec![cpu; 4],
                ..Default::default()
            },
            memory: MemorySample {
                used_pct: 40.0,
                used_bytes: 25_000_000_000,
                total_bytes: 64_000_000_000,
                ..Default::default()
            },
            disks: vec![DiskSample {
                index: 0,
                active_pct: 12.0,
                read_bps: 1000.0,
                write_bps: 2000.0,
                ..Default::default()
            }],
            network: vec![NetworkSample {
                id: "eth0".into(),
                recv_bps: 5000.0,
                send_bps: 1000.0,
                ..Default::default()
            }],
            gpus: vec![GpuSample {
                index: 0,
                util_pct: 20.0,
                temp_c: Some(gpu_temp),
                power_w: Some(50.0),
                ..Default::default()
            }],
            top_processes: vec![ProcessSample {
                pid: 1234,
                name: "rustc.exe".into(),
                cpu_pct: cpu,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn test_rollups_spikes_and_persistence() {
        let dir = std::env::temp_dir().join(format!("wpw_hist_test_{}", crate::model::now_unix_ms()));
        let alerts = AlertsConfig::default();
        let base_ts = crate::model::now_unix_ms() - 200_000;
        {
            let mut store = HistoryStore::new(&dir, 7);
            for i in 0..130u64 {
                let cpu = if i == 10 || i == 15 || i == 60 { 97.0 } else { (i % 50) as f32 };
                let temp = if i == 10 { 89.0 } else { 42.0 };
                store.push(&make_sample(base_ts + i * 1000, cpu, temp), &alerts);
            }
            let q1m = store.query(HistoryRange::M1, None, None);
            assert!(q1m.points.len() >= 59);
            assert_eq!(q1m.tier, "raw");

            // Cooldown deduplicates i=10 and i=15 -> only 2 CPU spikes (i=10, i=60)
            let cpu_spikes: Vec<_> = store.spikes.iter().filter(|s| s.metric == "cpu_pct").collect();
            assert_eq!(cpu_spikes.len(), 2);
            assert_eq!(cpu_spikes[0].top_process, "rustc.exe");
            assert_eq!(cpu_spikes[0].severity, SpikeSeverity::Critical);

            assert!(dir.join("history").join("medium.jsonl").exists());
            assert!(dir.join("history").join("long.jsonl").exists());

            let csv = store.export_csv(HistoryRange::M5, None, None);
            assert!(csv.starts_with("timestamp_iso,ts_ms,cpu_pct"));
            let json = store.export_json(HistoryRange::M5, None, None);
            assert!(json.contains("\"tier\""));
        }

        // Reload from disk and verify persistence
        let reloaded = HistoryStore::new(&dir, 7);
        let mut on_disk = 0;
        reloaded.raw_tier.read_range(0, u64::MAX, |_| on_disk += 1);
        assert_eq!(on_disk, 130);
        on_disk = 0;
        reloaded.medium_tier.read_range(0, u64::MAX, |_| on_disk += 1);
        assert!(on_disk > 0);
        assert!(!reloaded.spikes.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tier_rotates_and_range_reads_match_a_full_scan() {
        let dir = std::env::temp_dir().join(format!("wpw_tier_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut scratch = Vec::new();
        let mut t = Tier::open(&dir, "t", 1_000_000);
        for i in 0..2_500u64 {
            t.append(&HistoryPoint::from_sample(&make_sample(5_000_000 + i * 1_000, (i % 90) as f32, 40.0)), &mut scratch);
        }
        let read = |t: &Tier, a: u64, b: u64| {
            let mut v = Vec::new();
            t.read_range(a, b, |p| v.push(p.ts));
            v
        };
        // Two rotations: the oldest 1000 rows are gone, and the previous window is complete.
        let all = read(&t, 0, u64::MAX);
        assert_eq!((all.len(), all[0], *all.last().unwrap()), (1_500, 6_000_000, 7_499_000));
        for (a, b) in [(6_000_000, 6_000_500), (6_400_001, 6_900_000), (6_999_000, 7_001_000), (7_300_000, 9_000_000)] {
            let want: Vec<u64> = all.iter().copied().filter(|&ts| ts >= a && ts <= b).collect();
            assert_eq!(read(&t, a, b), want, "{a}..{b}");
        }
        // Reopening finds the same rows.
        let mut t = Tier::open(&dir, "t", 1_000_000);
        assert_eq!(read(&t, 0, u64::MAX), all);
        // A clock that jumps back starts a new segment instead of growing the current one.
        t.append(&HistoryPoint::from_sample(&make_sample(1_000_000, 10.0, 40.0)), &mut scratch);
        assert_eq!((t.first_ts, read(&t, 0, 2_000_000)), (1_000_000, vec![1_000_000]));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn long_queries_are_merged_but_keep_extremes_and_statistics() {
        let mut c = Collector::new(0, 24 * 60 * 60_000, MAX_QUERY_POINTS);
        for i in 0..8_640u64 {
            c.push(HistoryPoint::from_sample(&make_sample(i * 10_000, if i == 4_321 { 100.0 } else { 10.0 }, 40.0)));
        }
        assert_eq!((c.rows, c.cpu.len()), (8_640, 8_640));
        let pts = c.finish();
        assert!(pts.len() as u64 <= MAX_QUERY_POINTS + 1, "{}", pts.len());
        assert_eq!(pts.iter().map(|p| p.samples).sum::<u32>(), 8_640);
        assert_eq!(pts.iter().fold(0.0f32, |m, p| m.max(p.cpu_max)), 100.0);
    }

    #[test]
    fn charts_are_merged_but_exports_keep_every_row() {
        let dir = std::env::temp_dir().join(format!("wpw_export_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut store = HistoryStore::new(&dir, 7);
        let (t0, mut buf) = (1_700_000_000_000u64, Vec::new());
        for i in 0..3_000u64 {
            store.raw_tier.append(&HistoryPoint::from_sample(&make_sample(t0 + i * 1_000, 10.0, 40.0)), &mut buf);
        }
        let (from, to) = (Some(t0), Some(t0 + 3_600_000));
        assert!(store.query(HistoryRange::H1, from, to).points.len() <= 1_201);
        assert_eq!(store.export_csv(HistoryRange::H1, from, to).lines().count(), 3_001);
        let json: HistoryQueryResult = serde_json::from_str(&store.export_json(HistoryRange::H1, from, to)).unwrap();
        assert_eq!(json.points.len(), 3_000);
        let _ = fs::remove_dir_all(&dir);
    }
}
