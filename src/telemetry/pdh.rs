use crate::model::{DiskSample, GpuEnginesSample};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhGetFormattedCounterValue, PdhOpenQueryW, PdhRemoveCounter, PDH_FMT_COUNTERVALUE,
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_MORE_DATA,
};

type PdhQuery = isize;
type PdhCounter = isize;

#[derive(Debug, Default, Clone)]
pub struct PdhSnapshot {
    pub cpu_total_pct: f32,
    pub cpu_kernel_pct: f32,
    pub cpu_perf_pct: f32,
    pub cpu_interrupt_pct: f32,
    pub cpu_dpc_pct: f32,
    pub cpu_c1_pct: f32,
    pub cpu_c2_pct: f32,
    pub cpu_c3_pct: f32,
    pub cpu_interrupts_per_sec: f64,
    pub cores_pct: Vec<f32>,
    pub cores_mhz: Vec<u32>,
    pub cores_parked: Vec<bool>,
    pub cpu_package_power_w: Option<f32>,
    pub cpu_core_powers_w: Vec<(String, f32)>,
    pub disks: Vec<DiskSample>,
    pub gpu_engines: GpuEnginesSample,
    pub gpu_dedicated_used_bytes: u64,
    pub gpu_shared_used_bytes: u64,
}

pub struct PdhCollector {
    query: PdhQuery,
    cpu_total: PdhCounter,
    cpu_kernel: PdhCounter,
    cpu_perf: PdhCounter,
    cpu_interrupt: PdhCounter,
    cpu_dpc: PdhCounter,
    cpu_c1: PdhCounter,
    cpu_c2: PdhCounter,
    cpu_c3: PdhCounter,
    cpu_int_rate: PdhCounter,
    cpu_cores: PdhCounter,
    cpu_cores_mhz: PdhCounter,
    cpu_cores_parked: PdhCounter,
    energy_power: PdhCounter,
    disk_time: PdhCounter,
    disk_read_bps: PdhCounter,
    disk_write_bps: PdhCounter,
    disk_read_iops: PdhCounter,
    disk_write_iops: PdhCounter,
    disk_avg_sec: PdhCounter,
    disk_queue: PdhCounter,
    gpu_query: Option<PdhQuery>,
    gpu_engine: Option<PdhCounter>,
    gpu_ded_mem: Option<PdhCounter>,
    gpu_shared_mem: Option<PdhCounter>,
    last_gpu_refresh: Instant,
    byte_buf: Vec<u8>,
}

unsafe impl Send for PdhCollector {}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn add_counter(query: PdhQuery, path: &str) -> Option<PdhCounter> {
    let w = wide(path);
    let mut counter: PdhCounter = 0;
    let status = PdhAddEnglishCounterW(query, PCWSTR(w.as_ptr()), 0, &mut counter);
    if status == 0 {
        Some(counter)
    } else {
        None
    }
}

unsafe fn read_double(counter: PdhCounter) -> f64 {
    if counter == 0 {
        return 0.0;
    }
    let mut val = PDH_FMT_COUNTERVALUE::default();
    let status = PdhGetFormattedCounterValue(counter, PDH_FMT_DOUBLE, None, &mut val);
    if status == 0 {
        let d = val.Anonymous.doubleValue;
        if d.is_finite() { d } else { 0.0 }
    } else {
        0.0
    }
}

unsafe fn read_array(counter: PdhCounter, buf: &mut Vec<u8>) -> Vec<(String, f64)> {
    let mut out = Vec::new();
    if counter == 0 {
        return out;
    }
    let mut buf_size: u32 = 0;
    let mut item_count: u32 = 0;
    let status = PdhGetFormattedCounterArrayW(
        counter,
        PDH_FMT_DOUBLE,
        &mut buf_size,
        &mut item_count,
        None,
    );
    if status != PDH_MORE_DATA && status != 0 {
        return out;
    }
    if buf_size == 0 {
        return out;
    }
    if buf.len() < buf_size as usize {
        buf.resize(buf_size as usize + 1024, 0);
    }
    let mut actual_size = buf.len() as u32;
    let status2 = PdhGetFormattedCounterArrayW(
        counter,
        PDH_FMT_DOUBLE,
        &mut actual_size,
        &mut item_count,
        Some(buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W),
    );
    if status2 != 0 {
        return out;
    }
    let items = std::slice::from_raw_parts(
        buf.as_ptr() as *const PDH_FMT_COUNTERVALUE_ITEM_W,
        item_count as usize,
    );
    out.reserve(items.len());
    for item in items {
        let name = pwstr_to_string(item.szName);
        let d = item.FmtValue.Anonymous.doubleValue;
        let val = if d.is_finite() { d } else { 0.0 };
        out.push((name, val));
    }
    out
}

unsafe fn pwstr_to_string(p: PWSTR) -> String {
    if p.0.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while *p.0.add(len) != 0 {
        len += 1;
        if len > 512 {
            break;
        }
    }
    let slice = std::slice::from_raw_parts(p.0, len);
    String::from_utf16_lossy(slice)
}

fn parse_core_key(instance: &str) -> Option<(u32, u32)> {
    if instance.eq_ignore_ascii_case("_Total") || instance.contains("_Total") {
        return None;
    }
    let mut parts = instance.split(',');
    let sock = parts.next()?.trim().parse::<u32>().ok()?;
    let core = parts.next()?.trim().parse::<u32>().ok()?;
    Some((sock, core))
}

fn parse_disk_index(instance: &str) -> Option<u32> {
    if instance.eq_ignore_ascii_case("_Total") {
        return None;
    }
    let first = instance.split_whitespace().next()?;
    first.parse::<u32>().ok()
}

impl PdhCollector {
    pub fn new() -> Option<Self> {
        unsafe {
            let mut query: PdhQuery = 0;
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) != 0 {
                return None;
            }
            let cpu_total = add_counter(query, r"\Processor Information(_Total)\% Processor Utility")
                .or_else(|| add_counter(query, r"\Processor(_Total)\% Processor Time"))
                .unwrap_or(0);
            let cpu_kernel = add_counter(query, r"\Processor Information(_Total)\% Privileged Utility")
                .or_else(|| add_counter(query, r"\Processor(_Total)\% Privileged Time"))
                .unwrap_or(0);
            let cpu_perf = add_counter(query, r"\Processor Information(_Total)\% Processor Performance")
                .unwrap_or(0);
            let cpu_interrupt = add_counter(query, r"\Processor Information(_Total)\% Interrupt Time")
                .unwrap_or(0);
            let cpu_dpc = add_counter(query, r"\Processor Information(_Total)\% DPC Time")
                .unwrap_or(0);
            let cpu_c1 = add_counter(query, r"\Processor Information(_Total)\% C1 Time")
                .unwrap_or(0);
            let cpu_c2 = add_counter(query, r"\Processor Information(_Total)\% C2 Time")
                .unwrap_or(0);
            let cpu_c3 = add_counter(query, r"\Processor Information(_Total)\% C3 Time")
                .unwrap_or(0);
            let cpu_int_rate = add_counter(query, r"\Processor Information(_Total)\Interrupts/sec")
                .unwrap_or(0);
            let cpu_cores = add_counter(query, r"\Processor Information(*)\% Processor Utility")
                .or_else(|| add_counter(query, r"\Processor(*)\% Processor Time"))
                .unwrap_or(0);
            let cpu_cores_mhz = add_counter(query, r"\Processor Information(*)\Actual Frequency")
                .unwrap_or(0);
            let cpu_cores_parked = add_counter(query, r"\Processor Information(*)\Parking Status")
                .unwrap_or(0);
            let energy_power = add_counter(query, r"\Energy Meter(*)\Power")
                .unwrap_or(0);

            let disk_time = add_counter(query, r"\PhysicalDisk(*)\% Disk Time").unwrap_or(0);
            let disk_read_bps = add_counter(query, r"\PhysicalDisk(*)\Disk Read Bytes/sec").unwrap_or(0);
            let disk_write_bps = add_counter(query, r"\PhysicalDisk(*)\Disk Write Bytes/sec").unwrap_or(0);
            let disk_read_iops = add_counter(query, r"\PhysicalDisk(*)\Disk Reads/sec").unwrap_or(0);
            let disk_write_iops = add_counter(query, r"\PhysicalDisk(*)\Disk Writes/sec").unwrap_or(0);
            let disk_avg_sec = add_counter(query, r"\PhysicalDisk(*)\Avg. Disk sec/Transfer").unwrap_or(0);
            let disk_queue = add_counter(query, r"\PhysicalDisk(*)\Current Disk Queue Length").unwrap_or(0);

            // Separate query for volatile GPU Engine instances so closing PIDs never disturb CPU/Disk.
            let mut gpu_query: PdhQuery = 0;
            let (gpu_q_opt, gpu_engine, gpu_ded_mem, gpu_shared_mem) =
                if PdhOpenQueryW(PCWSTR::null(), 0, &mut gpu_query) == 0 {
                    let eng = add_counter(gpu_query, r"\GPU Engine(*)\Utilization Percentage");
                    let ded = add_counter(gpu_query, r"\GPU Adapter Memory(*)\Dedicated Usage");
                    let shr = add_counter(gpu_query, r"\GPU Adapter Memory(*)\Shared Usage");
                    (Some(gpu_query), eng, ded, shr)
                } else {
                    (None, None, None, None)
                };

            let _ = PdhCollectQueryData(query);
            if let Some(gq) = gpu_q_opt {
                let _ = PdhCollectQueryData(gq);
            }

            Some(Self {
                query,
                cpu_total,
                cpu_kernel,
                cpu_perf,
                cpu_interrupt,
                cpu_dpc,
                cpu_c1,
                cpu_c2,
                cpu_c3,
                cpu_int_rate,
                cpu_cores,
                cpu_cores_mhz,
                cpu_cores_parked,
                energy_power,
                disk_time,
                disk_read_bps,
                disk_write_bps,
                disk_read_iops,
                disk_write_iops,
                disk_avg_sec,
                disk_queue,
                gpu_query: gpu_q_opt,
                gpu_engine,
                gpu_ded_mem,
                gpu_shared_mem,
                last_gpu_refresh: Instant::now(),
                byte_buf: Vec::with_capacity(64 * 1024),
            })
        }
    }

    fn refresh_gpu_counters(&mut self) {
        unsafe {
            if let Some(gq) = self.gpu_query {
                if let Some(c) = self.gpu_engine.take() {
                    let _ = PdhRemoveCounter(c);
                }
                if let Some(c) = self.gpu_ded_mem.take() {
                    let _ = PdhRemoveCounter(c);
                }
                if let Some(c) = self.gpu_shared_mem.take() {
                    let _ = PdhRemoveCounter(c);
                }
                self.gpu_engine = add_counter(gq, r"\GPU Engine(*)\Utilization Percentage");
                self.gpu_ded_mem = add_counter(gq, r"\GPU Adapter Memory(*)\Dedicated Usage");
                self.gpu_shared_mem = add_counter(gq, r"\GPU Adapter Memory(*)\Shared Usage");
                let _ = PdhCollectQueryData(gq);
            }
            self.last_gpu_refresh = Instant::now();
        }
    }

    pub fn sample(&mut self) -> PdhSnapshot {
        let mut snap = PdhSnapshot::default();
        unsafe {
            if PdhCollectQueryData(self.query) == 0 {
                snap.cpu_total_pct = (read_double(self.cpu_total) as f32).clamp(0.0, 100.0);
                snap.cpu_kernel_pct = (read_double(self.cpu_kernel) as f32).clamp(0.0, 100.0);
                snap.cpu_perf_pct = read_double(self.cpu_perf) as f32;
                snap.cpu_interrupt_pct = (read_double(self.cpu_interrupt) as f32).clamp(0.0, 100.0);
                snap.cpu_dpc_pct = (read_double(self.cpu_dpc) as f32).clamp(0.0, 100.0);
                snap.cpu_c1_pct = (read_double(self.cpu_c1) as f32).clamp(0.0, 100.0);
                snap.cpu_c2_pct = (read_double(self.cpu_c2) as f32).clamp(0.0, 100.0);
                snap.cpu_c3_pct = (read_double(self.cpu_c3) as f32).clamp(0.0, 100.0);
                snap.cpu_interrupts_per_sec = read_double(self.cpu_int_rate).max(0.0);

                // Sort logical processors numerically by (socket, core).
                let mut cores: Vec<((u32, u32), f32)> = Vec::new();
                for (name, val) in read_array(self.cpu_cores, &mut self.byte_buf) {
                    if let Some(key) = parse_core_key(&name) {
                        cores.push((key, (val as f32).clamp(0.0, 100.0)));
                    }
                }
                cores.sort_by_key(|(k, _)| *k);
                snap.cores_pct = cores.into_iter().map(|(_, v)| v).collect();

                let mut mhz_list: Vec<((u32, u32), u32)> = Vec::new();
                for (name, val) in read_array(self.cpu_cores_mhz, &mut self.byte_buf) {
                    if let Some(key) = parse_core_key(&name) {
                        mhz_list.push((key, val.max(0.0).round() as u32));
                    }
                }
                mhz_list.sort_by_key(|(k, _)| *k);
                snap.cores_mhz = mhz_list.into_iter().map(|(_, v)| v).collect();

                let mut parked_list: Vec<((u32, u32), bool)> = Vec::new();
                for (name, val) in read_array(self.cpu_cores_parked, &mut self.byte_buf) {
                    if let Some(key) = parse_core_key(&name) {
                        parked_list.push((key, val > 0.5));
                    }
                }
                parked_list.sort_by_key(|(k, _)| *k);
                snap.cores_parked = parked_list.into_iter().map(|(_, v)| v).collect();

                // RAPL Energy Meter (Windows reports milliwatts -> divide by 1000 for Watts!)
                let mut core_pwrs: Vec<(u32, String, f32)> = Vec::new();
                for (name, val) in read_array(self.energy_power, &mut self.byte_buf) {
                    if val <= 0.0 || name.eq_ignore_ascii_case("_Total") {
                        continue;
                    }
                    let lower = name.to_lowercase();
                    let watts = (val / 1000.0) as f32;
                    if lower.contains("_pkg") {
                        snap.cpu_package_power_w = Some(watts);
                    } else if let Some(pos) = lower.find("_core") {
                        let rest = &lower[pos + 5..];
                        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                        if let Ok(cidx) = digits.parse::<u32>() {
                            core_pwrs.push((cidx, format!("Core {}", cidx), watts));
                        }
                    }
                }
                core_pwrs.sort_by_key(|(idx, _, _)| *idx);
                snap.cpu_core_powers_w = core_pwrs.into_iter().map(|(_, lbl, w)| (lbl, w)).collect();

                // Aggregate PhysicalDisk metrics by leading integer disk index.
                let mut disks: BTreeMap<u32, DiskSample> = BTreeMap::new();
                for (name, val) in read_array(self.disk_time, &mut self.byte_buf) {
                    if let Some(idx) = parse_disk_index(&name) {
                        disks.entry(idx).or_insert_with(|| DiskSample {
                            index: idx,
                            ..Default::default()
                        }).active_pct = (val as f32).clamp(0.0, 100.0);
                    }
                }
                for (name, val) in read_array(self.disk_read_bps, &mut self.byte_buf) {
                    if let Some(idx) = parse_disk_index(&name) {
                        disks.entry(idx).or_insert_with(|| DiskSample {
                            index: idx,
                            ..Default::default()
                        }).read_bps = val.max(0.0);
                    }
                }
                for (name, val) in read_array(self.disk_write_bps, &mut self.byte_buf) {
                    if let Some(idx) = parse_disk_index(&name) {
                        disks.entry(idx).or_insert_with(|| DiskSample {
                            index: idx,
                            ..Default::default()
                        }).write_bps = val.max(0.0);
                    }
                }
                for (name, val) in read_array(self.disk_read_iops, &mut self.byte_buf) {
                    if let Some(idx) = parse_disk_index(&name) {
                        disks.entry(idx).or_insert_with(|| DiskSample {
                            index: idx,
                            ..Default::default()
                        }).read_iops = val.max(0.0);
                    }
                }
                for (name, val) in read_array(self.disk_write_iops, &mut self.byte_buf) {
                    if let Some(idx) = parse_disk_index(&name) {
                        disks.entry(idx).or_insert_with(|| DiskSample {
                            index: idx,
                            ..Default::default()
                        }).write_iops = val.max(0.0);
                    }
                }
                for (name, val) in read_array(self.disk_avg_sec, &mut self.byte_buf) {
                    if let Some(idx) = parse_disk_index(&name) {
                        disks.entry(idx).or_insert_with(|| DiskSample {
                            index: idx,
                            ..Default::default()
                        }).avg_response_ms = (val * 1000.0).max(0.0) as f32;
                    }
                }
                for (name, val) in read_array(self.disk_queue, &mut self.byte_buf) {
                    if let Some(idx) = parse_disk_index(&name) {
                        disks.entry(idx).or_insert_with(|| DiskSample {
                            index: idx,
                            ..Default::default()
                        }).queue_length = val.max(0.0) as f32;
                    }
                }
                snap.disks = disks.into_values().collect();
            }

            if self.last_gpu_refresh.elapsed() >= Duration::from_secs(5) {
                self.refresh_gpu_counters();
            }
            if let Some(gq) = self.gpu_query {
                if PdhCollectQueryData(gq) == 0 {
                    if let Some(eng) = self.gpu_engine {
                        let mut d3d = 0.0f64;
                        let mut copy = 0.0f64;
                        let mut vdec = 0.0f64;
                        let mut venc = 0.0f64;
                        let mut comp = 0.0f64;
                        for (name, val) in read_array(eng, &mut self.byte_buf) {
                            let v = val.max(0.0);
                            if v <= 0.001 {
                                continue;
                            }
                            if name.contains("engtype_3D") {
                                d3d += v;
                            } else if name.contains("engtype_Copy") {
                                copy += v;
                            } else if name.contains("engtype_VideoDecode") {
                                vdec += v;
                            } else if name.contains("engtype_VideoEncode") {
                                venc += v;
                            } else if name.contains("engtype_Compute") {
                                comp += v;
                            }
                        }
                        snap.gpu_engines = GpuEnginesSample {
                            d3d_pct: (d3d as f32).clamp(0.0, 100.0),
                            copy_pct: (copy as f32).clamp(0.0, 100.0),
                            video_decode_pct: (vdec as f32).clamp(0.0, 100.0),
                            video_encode_pct: (venc as f32).clamp(0.0, 100.0),
                            compute_pct: (comp as f32).clamp(0.0, 100.0),
                        };
                    }
                    if let Some(ded) = self.gpu_ded_mem {
                        let mut max_ded = 0u64;
                        for (_, val) in read_array(ded, &mut self.byte_buf) {
                            let b = val.max(0.0) as u64;
                            if b > max_ded {
                                max_ded = b;
                            }
                        }
                        snap.gpu_dedicated_used_bytes = max_ded;
                    }
                    if let Some(shr) = self.gpu_shared_mem {
                        let mut max_shr = 0u64;
                        for (_, val) in read_array(shr, &mut self.byte_buf) {
                            let b = val.max(0.0) as u64;
                            if b > max_shr {
                                max_shr = b;
                            }
                        }
                        snap.gpu_shared_used_bytes = max_shr;
                    }
                } else {
                    self.refresh_gpu_counters();
                }
            }
        }
        snap
    }
}

impl Drop for PdhCollector {
    fn drop(&mut self) {
        unsafe {
            if self.query != 0 {
                let _ = PdhCloseQuery(self.query);
            }
            if let Some(gq) = self.gpu_query {
                let _ = PdhCloseQuery(gq);
            }
        }
    }
}
