use crate::config::AlertsConfig;
use crate::format::{compute_stats, format_iso_utc};
use crate::model::{
    HistoryPoint, HistoryQueryResult, HistoryRange, SpikeEvent, SpikeSeverity, TelemetrySample,
};
use std::collections::{HashMap, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

const RAW_CAP: usize = 3_600; // 1h @ 1s on disk
const RAW_MEM_CAP: usize = 120; // 2m @ 1s resident in daemon RAM (~48 KB max); 1h on disk
const MEDIUM_CAP: usize = 8_640; // 24h @ 10s on disk
const LONG_CAP: usize = 10_080; // 7d @ 60s on disk
const SPIKE_CAP: usize = 500;
const SPIKE_MEM_CAP: usize = 64;
const SPIKE_COOLDOWN_MS: u64 = 30_000;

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
    disk_active: HashMap<u32, f64>,
    disk_read: HashMap<u32, f64>,
    disk_write: HashMap<u32, f64>,
    disk_iops: HashMap<u32, f64>,
    disk_resp: HashMap<u32, f64>,
    net_recv_sum: f64,
    net_send_sum: f64,
    net_pkts_sum: f64,
    net_adapters: HashMap<String, (f64, f64)>,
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
            disk_active: HashMap::new(),
            disk_read: HashMap::new(),
            disk_write: HashMap::new(),
            disk_iops: HashMap::new(),
            disk_resp: HashMap::new(),
            net_recv_sum: 0.0,
            net_send_sum: 0.0,
            net_pkts_sum: 0.0,
            net_adapters: HashMap::new(),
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
            *self.disk_active.entry(idx).or_insert(0.0) += v as f64;
        }
        for &(idx, v) in &p.disk_read_bps {
            *self.disk_read.entry(idx).or_insert(0.0) += v;
        }
        for &(idx, v) in &p.disk_write_bps {
            *self.disk_write.entry(idx).or_insert(0.0) += v;
        }
        for &(idx, v) in &p.disk_iops {
            *self.disk_iops.entry(idx).or_insert(0.0) += v;
        }
        for &(idx, v) in &p.disk_resp_ms {
            *self.disk_resp.entry(idx).or_insert(0.0) += v as f64;
        }
        self.net_recv_sum += p.net_recv_bps;
        self.net_send_sum += p.net_send_bps;
        self.net_pkts_sum += p.net_packets_ps;
        for (id, r, s) in &p.net_adapters {
            let e = self.net_adapters.entry(id.clone()).or_insert((0.0, 0.0));
            e.0 += r;
            e.1 += s;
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
            .map(|(id, (r, s))| (id, r / c, s / c))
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
    /// Only the most recent 15m of raw points live in daemon RAM; older raw (up to 1h),
    /// medium (24h), and long (7d) tiers live on disk and load lazily only when queried.
    raw: VecDeque<HistoryPoint>,
    spikes: VecDeque<SpikeEvent>,
    cur_medium: Option<BucketAgg>,
    cur_long: Option<BucketAgg>,
    last_spike_ts: HashMap<String, u64>,
    next_spike_id: u64,
    ticks_since_raw_compact: u32,
    json_scratch: Vec<u8>,
}

impl HistoryStore {
    pub fn new(base_dir: &Path, retention_days: u32) -> Self {
        let dir = base_dir.join("history");
        let _ = fs::create_dir_all(&dir);
        let cutoff = crate::model::now_unix_ms()
            .saturating_sub((retention_days.max(1) as u64) * 24 * 60 * 60 * 1000);

        // Compact disk files on startup and keep only the bounded tail in daemon RAM.
        let mut raw_all = load_jsonl::<HistoryPoint>(&dir.join("raw_checkpoint.jsonl"), RAW_CAP, cutoff);
        let _ = rewrite_jsonl(&dir.join("raw_checkpoint.jsonl"), &raw_all);
        while raw_all.len() > RAW_MEM_CAP {
            raw_all.pop_front();
        }

        let medium_all = load_jsonl::<HistoryPoint>(&dir.join("medium.jsonl"), MEDIUM_CAP, cutoff);
        let _ = rewrite_jsonl(&dir.join("medium.jsonl"), &medium_all);
        drop(medium_all);

        let long_all = load_jsonl::<HistoryPoint>(&dir.join("long.jsonl"), LONG_CAP, cutoff);
        let _ = rewrite_jsonl(&dir.join("long.jsonl"), &long_all);
        drop(long_all);

        let mut spikes_all = load_jsonl::<SpikeEvent>(&dir.join("spikes.jsonl"), SPIKE_CAP, cutoff);
        let next_spike_id = spikes_all.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        let _ = rewrite_jsonl(&dir.join("spikes.jsonl"), &spikes_all);
        while spikes_all.len() > SPIKE_MEM_CAP {
            spikes_all.pop_front();
        }

        Self {
            dir,
            raw: raw_all,
            spikes: spikes_all,
            cur_medium: None,
            cur_long: None,
            last_spike_ts: HashMap::new(),
            next_spike_id,
            ticks_since_raw_compact: 0,
            json_scratch: Vec::with_capacity(512),
        }
    }

    pub fn push(&mut self, sample: &TelemetrySample, alerts: &AlertsConfig) {
        let pt = HistoryPoint::from_sample(sample);
        self.raw.push_back(pt.clone());
        while self.raw.len() > RAW_MEM_CAP {
            self.raw.pop_front();
        }
        append_jsonl_buf(&self.dir.join("raw_checkpoint.jsonl"), &pt, &mut self.json_scratch);

        // 10s medium bucket (flushed directly to disk)
        let m_start = (pt.ts / 10_000) * 10_000;
        let flush_med = match &self.cur_medium {
            Some(b) => b.bucket_start_ms != m_start,
            None => false,
        };
        if flush_med {
            if let Some(done) = self.cur_medium.take() {
                let agg_pt = done.finalize();
                append_jsonl_buf(&self.dir.join("medium.jsonl"), &agg_pt, &mut self.json_scratch);
            }
        }
        self.cur_medium
            .get_or_insert_with(|| BucketAgg::new(m_start))
            .push(&pt);

        // 60s long bucket (flushed directly to disk)
        let l_start = (pt.ts / 60_000) * 60_000;
        let flush_long = match &self.cur_long {
            Some(b) => b.bucket_start_ms != l_start,
            None => false,
        };
        if flush_long {
            if let Some(done) = self.cur_long.take() {
                let agg_pt = done.finalize();
                append_jsonl_buf(&self.dir.join("long.jsonl"), &agg_pt, &mut self.json_scratch);
            }
        }
        self.cur_long
            .get_or_insert_with(|| BucketAgg::new(l_start))
            .push(&pt);

        // Spike detection
        self.detect_spikes(sample, alerts);

        // Periodically compact raw_checkpoint.jsonl to stay capped at 1h (RAW_CAP)
        self.ticks_since_raw_compact += 1;
        if self.ticks_since_raw_compact >= 300 {
            self.ticks_since_raw_compact = 0;
            self.save_raw_checkpoint();
        }
    }

    pub fn save_raw_checkpoint(&self) {
        let path = self.dir.join("raw_checkpoint.jsonl");
        let existing = load_jsonl::<HistoryPoint>(&path, RAW_CAP, 0);
        if existing.is_empty() && !self.raw.is_empty() {
            let _ = rewrite_jsonl(&path, &self.raw);
        } else if !existing.is_empty() {
            let _ = rewrite_jsonl(&path, &existing);
        }
    }

    pub fn clear(&mut self) {
        self.raw.clear();
        self.spikes.clear();
        self.cur_medium = None;
        self.cur_long = None;
        self.last_spike_ts.clear();
        for name in ["raw_checkpoint.jsonl", "medium.jsonl", "long.jsonl", "spikes.jsonl"] {
            let _ = fs::remove_file(self.dir.join(name));
        }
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

    pub fn query(
        &self,
        range: HistoryRange,
        from_ts: Option<u64>,
        to_ts: Option<u64>,
    ) -> HistoryQueryResult {
        let now = self.raw.back().map(|p| p.ts).unwrap_or_else(crate::model::now_unix_ms);
        let to = to_ts.unwrap_or(now);
        let from = from_ts.unwrap_or_else(|| to.saturating_sub(range.duration_ms()));
        let span = to.saturating_sub(from);

        let oldest_mem_ts = self.raw.front().map(|p| p.ts).unwrap_or(u64::MAX);
        let (tier, source): (&str, Vec<HistoryPoint>) = if span <= 65 * 60_000 {
            if from >= oldest_mem_ts {
                ("raw", self.raw.iter().filter(|p| p.ts >= from && p.ts <= to).cloned().collect())
            } else {
                let disk = load_jsonl::<HistoryPoint>(&self.dir.join("raw_checkpoint.jsonl"), RAW_CAP, from);
                ("raw", disk.into_iter().filter(|p| p.ts >= from && p.ts <= to).collect())
            }
        } else if span <= 25 * 60 * 60_000 {
            let disk = load_jsonl::<HistoryPoint>(&self.dir.join("medium.jsonl"), MEDIUM_CAP, from);
            let mut pts: Vec<HistoryPoint> = disk.into_iter().filter(|p| p.ts >= from && p.ts <= to).collect();
            if pts.len() < 3 {
                let rdisk = load_jsonl::<HistoryPoint>(&self.dir.join("raw_checkpoint.jsonl"), RAW_CAP, from);
                pts = rdisk.into_iter().filter(|p| p.ts >= from && p.ts <= to).collect();
            }
            ("medium", pts)
        } else {
            let ldisk = load_jsonl::<HistoryPoint>(&self.dir.join("long.jsonl"), LONG_CAP, from);
            let mut pts: Vec<HistoryPoint> = ldisk.into_iter().filter(|p| p.ts >= from && p.ts <= to).collect();
            if pts.len() < 3 {
                let mdisk = load_jsonl::<HistoryPoint>(&self.dir.join("medium.jsonl"), MEDIUM_CAP, from);
                pts = mdisk.into_iter().filter(|p| p.ts >= from && p.ts <= to).collect();
            }
            if pts.len() < 3 {
                let rdisk = load_jsonl::<HistoryPoint>(&self.dir.join("raw_checkpoint.jsonl"), RAW_CAP, from);
                pts = rdisk.into_iter().filter(|p| p.ts >= from && p.ts <= to).collect();
            }
            ("long", pts)
        };

        let cpu_vals: Vec<f64> = source.iter().map(|p| p.cpu_pct as f64).collect();
        let mem_vals: Vec<f64> = source.iter().map(|p| p.mem_pct as f64).collect();
        let gpu_vals: Vec<f64> = source.iter().map(|p| p.gpu_pct as f64).collect();
        let temp_vals: Vec<f64> = source
            .iter()
            .filter_map(|p| p.gpu_temp_c.map(|t| t as f64))
            .collect();
        let recv_vals: Vec<f64> = source.iter().map(|p| p.net_recv_bps).collect();
        let send_vals: Vec<f64> = source.iter().map(|p| p.net_send_bps).collect();

        let mut disk_series: HashMap<u32, Vec<f64>> = HashMap::new();
        for p in &source {
            for &(idx, v) in &p.disk_active_pct {
                disk_series.entry(idx).or_default().push(v as f64);
            }
        }
        let mut disk_stats: Vec<_> = disk_series
            .into_iter()
            .map(|(idx, vals)| (idx, compute_stats(&vals)))
            .collect();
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
            points: source,
            spikes,
            cpu_stats: compute_stats(&cpu_vals),
            mem_stats: compute_stats(&mem_vals),
            gpu_stats: compute_stats(&gpu_vals),
            gpu_temp_stats: compute_stats(&temp_vals),
            net_recv_stats: compute_stats(&recv_vals),
            net_send_stats: compute_stats(&send_vals),
            disk_stats,
        }
    }

    pub fn recent_spikes(&self, limit: usize) -> Vec<SpikeEvent> {
        self.spikes.iter().rev().take(limit).cloned().collect()
    }

    pub fn export_csv(&self, range: HistoryRange, from_ts: Option<u64>, to_ts: Option<u64>) -> String {
        let q = self.query(range, from_ts, to_ts);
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
        let q = self.query(range, from_ts, to_ts);
        serde_json::to_string_pretty(&q).unwrap_or_else(|_| "{}".to_string())
    }
}

fn append_jsonl_buf<T: serde::Serialize>(path: &Path, item: &T, scratch: &mut Vec<u8>) {
    scratch.clear();
    if serde_json::to_writer(&mut *scratch, item).is_ok() {
        scratch.push(b'\n');
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
            let _ = f.write_all(scratch);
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
impl HasTs for HistoryPoint {
    fn ts_ms(&self) -> u64 {
        self.ts
    }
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
            store.save_raw_checkpoint();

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

        // Reload from disk and verify persistence (raw tail capped at RAW_MEM_CAP, full 130 on disk!)
        let reloaded = HistoryStore::new(&dir, 7);
        assert_eq!(reloaded.raw.len(), 130usize.min(RAW_MEM_CAP));
        assert_eq!(
            load_jsonl::<HistoryPoint>(&dir.join("history").join("raw_checkpoint.jsonl"), RAW_CAP, 0).len(),
            130
        );
        assert!(!load_jsonl::<HistoryPoint>(&dir.join("history").join("medium.jsonl"), MEDIUM_CAP, 0).is_empty());
        assert!(!reloaded.spikes.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
