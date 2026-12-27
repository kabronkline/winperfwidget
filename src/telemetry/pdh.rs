//! Zero-PDH native Windows telemetry collector.
//!
//! Replaces `pdh.dll` (which eagerly loads ~3.34 MB of English counter string tables and query
//! heaps from `Perflib\009`) with:
//! - **Perflib V2** (`advapi32.dll` `PerfOpenQueryHandle` / `PerfQueryCounterData`, ~17 KB buffer!)
//!   for `Processor Information` (24-core Utility, Privileged, Performance, Actual MHz, Parking,
//!   C1/C2/C3, Interrupts/DPC) and `Energy Meter` (RAPL Package & Per-Core Watts).
//! - **`IOCTL_DISK_PERFORMANCE`** (`DeviceIoControl`, 88 bytes/disk, non-admin) for PhysicalDisk
//!   active %, read/write throughput, IOPS, average response latency, and queue depth.

use crate::model::{DiskSample, GpuEnginesSample};
use std::collections::HashMap;
use std::ffi::c_void;
use std::time::Instant;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;

const IOCTL_DISK_PERFORMANCE: u32 = 0x0007_0020;
const PERF_WILDCARD_COUNTER: u32 = 0xFFFF_FFFF;
const PERF_WILDCARD_INSTANCE_ID: u32 = 0xFFFF_FFFF;
const PERF_COUNTERSET: u32 = 6;

// Standard Windows Perflib V2 GUIDs (little-endian layout matching windows GUID struct).
#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

// Processor Information: {b4fc721a-0378-476f-89ba-a5a79f810b36}
const GUID_PROCESSOR_INFO: Guid = Guid {
    data1: 0xb4fc_721a,
    data2: 0x0378,
    data3: 0x476f,
    data4: [0x89, 0xba, 0xa5, 0xa7, 0x9f, 0x81, 0x0b, 0x36],
};

// Energy Meter (RAPL): {06ebf20d-17fb-4338-a08d-7a99f17ca678}
const GUID_ENERGY_METER: Guid = Guid {
    data1: 0x06eb_f20d,
    data2: 0x17fb,
    data3: 0x4338,
    data4: [0xa0, 0x8d, 0x7a, 0x99, 0xf1, 0x7c, 0xa6, 0x78],
};

#[repr(C)]
struct PerfCounterIdentifier {
    counter_set_guid: Guid,
    status: u32,
    size: u32,
    counter_id: u32,
    instance_id: u32,
    index: u32,
    reserved: u32,
    wildcard_name: [u16; 2], // "*\0"
    pad: [u16; 2],           // align to 48 bytes
}

#[link(name = "advapi32")]
extern "system" {
    fn PerfOpenQueryHandle(machine: *const u16, ph_query: *mut *mut c_void) -> u32;
    fn PerfCloseQueryHandle(h_query: *mut c_void) -> u32;
    fn PerfAddCounters(h_query: *mut c_void, p_counters: *mut u8, cb_counters: u32) -> u32;
    fn PerfQueryCounterData(
        h_query: *mut c_void,
        p_data: *mut u8,
        cb_data: u32,
        pcb_needed: *mut u32,
    ) -> u32;
}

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

#[derive(Clone, Copy, Default)]
struct ProcPrev {
    time_100ns: i64,
    proc_time: i64,
    priv_time: i64,
    interrupts: u64,
    dpc_time: i64,
    int_time: i64,
    c1_time: i64,
    c2_time: i64,
    c3_time: i64,
    perf_num: i64,
    perf_base: i64,
    util_num: i64,
    util_base: i64,
    priv_util_num: i64,
    priv_util_base: i64,
    actual_freq_num: i64,
    actual_freq_base: i64,
    parked: bool,
}

#[derive(Clone, Copy, Default)]
struct EnergyPrev {
    energy: u64,
    time_100ns: u64,
    power_num: i64,
    power_base: i64,
}

#[derive(Clone, Copy, Default)]
struct DiskRaw {
    bytes_read: i64,
    bytes_written: i64,
    read_time: i64,
    write_time: i64,
    idle_time: i64,
    read_count: u32,
    write_count: u32,
    queue_depth: u32,
    query_time: i64,
}

struct DiskHandleEntry {
    index: u32,
    handle: HANDLE,
    prev: Option<DiskRaw>,
    prev_at: Instant,
}

impl Drop for DiskHandleEntry {
    fn drop(&mut self) {
        unsafe {
            if !self.handle.0.is_null() && self.handle != INVALID_HANDLE_VALUE {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

pub struct PdhCollector {
    perf_query: *mut c_void,
    pi_index: u32,
    em_index: u32,
    data_buf: Vec<u8>,
    prev_pi: HashMap<String, ProcPrev>,
    prev_em: HashMap<String, EnergyPrev>,
    prev_perf_100ns: i64,
    disks: Vec<DiskHandleEntry>,
}

unsafe impl Send for PdhCollector {}

fn read_u32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}
fn read_i64(b: &[u8], o: usize) -> i64 {
    i64::from_le_bytes([
        b[o], b[o + 1], b[o + 2], b[o + 3], b[o + 4], b[o + 5], b[o + 6], b[o + 7],
    ])
}
fn read_u64(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes([
        b[o], b[o + 1], b[o + 2], b[o + 3], b[o + 4], b[o + 5], b[o + 6], b[o + 7],
    ])
}

fn read_utf16_z(b: &[u8], o: usize, max_bytes: usize) -> String {
    let end = (o + max_bytes).min(b.len());
    let mut u16s = Vec::new();
    let mut p = o;
    while p + 2 <= end {
        let v = u16::from_le_bytes([b[p], b[p + 1]]);
        if v == 0 {
            break;
        }
        u16s.push(v);
        p += 2;
    }
    String::from_utf16_lossy(&u16s)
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

fn open_disk_perf_handle(index: u32) -> Option<HANDLE> {
    let path: Vec<u16> = format!(r"\\.\PhysicalDrive{}", index)
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let h = CreateFileW(
            PCWSTR(path.as_ptr()),
            0, // Zero access mask works non-admin for IOCTL_DISK_PERFORMANCE
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            Default::default(),
            HANDLE::default(),
        )
        .ok()?;
        if h == INVALID_HANDLE_VALUE || h.0.is_null() {
            return None;
        }
        Some(h)
    }
}

fn read_disk_perf(h: HANDLE) -> Option<DiskRaw> {
    let mut buf = [0u8; 128];
    let mut ret: u32 = 0;
    let ok = unsafe {
        DeviceIoControl(
            h,
            IOCTL_DISK_PERFORMANCE,
            None,
            0,
            Some(buf.as_mut_ptr() as *mut c_void),
            buf.len() as u32,
            Some(&mut ret),
            None,
        )
        .is_ok()
    };
    if !ok || ret < 64 {
        return None;
    }
    Some(DiskRaw {
        bytes_read: read_i64(&buf, 0),
        bytes_written: read_i64(&buf, 8),
        read_time: read_i64(&buf, 16),
        write_time: read_i64(&buf, 24),
        idle_time: read_i64(&buf, 32),
        read_count: read_u32(&buf, 40),
        write_count: read_u32(&buf, 44),
        queue_depth: read_u32(&buf, 48),
        query_time: read_i64(&buf, 56),
    })
}

fn make_identifier(guid: Guid) -> PerfCounterIdentifier {
    PerfCounterIdentifier {
        counter_set_guid: guid,
        status: 0,
        size: std::mem::size_of::<PerfCounterIdentifier>() as u32,
        counter_id: PERF_WILDCARD_COUNTER,
        instance_id: PERF_WILDCARD_INSTANCE_ID,
        index: 0,
        reserved: 0,
        wildcard_name: [b'*' as u16, 0],
        pad: [0, 0],
    }
}

impl PdhCollector {
    pub fn new(_with_gpu: bool) -> Option<Self> {
        unsafe {
            let mut hq: *mut c_void = std::ptr::null_mut();
            let mut pi_index = u32::MAX;
            let mut em_index = u32::MAX;
            if PerfOpenQueryHandle(std::ptr::null(), &mut hq) == 0 && !hq.is_null() {
                let mut ids = [
                    make_identifier(GUID_PROCESSOR_INFO),
                    make_identifier(GUID_ENERGY_METER),
                ];
                let cb = std::mem::size_of_val(&ids) as u32;
                let _ = PerfAddCounters(hq, ids.as_mut_ptr() as *mut u8, cb);
                if ids[0].status == 0 {
                    pi_index = ids[0].index;
                }
                if ids[1].status == 0 {
                    em_index = ids[1].index;
                }
            }

            let mut disks = Vec::new();
            for idx in 0..16u32 {
                if let Some(h) = open_disk_perf_handle(idx) {
                    let prev = read_disk_perf(h);
                    if prev.is_some() {
                        disks.push(DiskHandleEntry {
                            index: idx,
                            handle: h,
                            prev,
                            prev_at: Instant::now(),
                        });
                    } else {
                        let _ = CloseHandle(h);
                    }
                }
            }

            let mut col = Self {
                perf_query: hq,
                pi_index,
                em_index,
                data_buf: vec![0u8; 20 * 1024],
                prev_pi: HashMap::new(),
                prev_em: HashMap::new(),
                prev_perf_100ns: 0,
                disks,
            };
            // Prime Perflib V2 baselines so the very first caller sample produces rates cleanly.
            let _ = col.sample();
            Some(col)
        }
    }

    pub fn sample(&mut self) -> PdhSnapshot {
        let mut snap = PdhSnapshot::default();
        self.sample_perflib(&mut snap);
        self.sample_disks(&mut snap);
        snap
    }

    fn sample_disks(&mut self, snap: &mut PdhSnapshot) {
        let now = Instant::now();
        snap.disks.reserve(self.disks.len());
        for d in &mut self.disks {
            let Some(cur) = read_disk_perf(d.handle) else {
                continue;
            };
            let wall_100ns = now
                .duration_since(d.prev_at)
                .as_nanos()
                .max(1_000_000) as f64
                / 100.0;
            d.prev_at = now;

            if let Some(prev) = d.prev {
                let dt_100ns = (cur.query_time - prev.query_time) as f64;
                let span = if dt_100ns > 1_000.0 { dt_100ns } else { wall_100ns };
                let dt_sec = (span / 10_000_000.0).max(0.001);

                let d_read = (cur.bytes_read - prev.bytes_read).max(0) as f64;
                let d_write = (cur.bytes_written - prev.bytes_written).max(0) as f64;
                let d_rt = (cur.read_time - prev.read_time).max(0) as f64;
                let d_wt = (cur.write_time - prev.write_time).max(0) as f64;
                let d_idle = (cur.idle_time - prev.idle_time).max(0) as f64;
                let d_rc = cur.read_count.wrapping_sub(prev.read_count) as f64;
                let d_wc = cur.write_count.wrapping_sub(prev.write_count) as f64;
                let ops = d_rc + d_wc;

                let active = ((1.0 - (d_idle / span)) * 100.0).clamp(0.0, 100.0) as f32;
                let avg_ms = if ops > 0.0 {
                    (((d_rt + d_wt) / ops) / 10_000.0).max(0.0) as f32
                } else {
                    0.0
                };
                snap.disks.push(DiskSample {
                    index: d.index,
                    active_pct: active,
                    read_bps: d_read / dt_sec,
                    write_bps: d_write / dt_sec,
                    read_iops: d_rc / dt_sec,
                    write_iops: d_wc / dt_sec,
                    avg_response_ms: avg_ms,
                    queue_length: cur.queue_depth as f32,
                    temp_c: None,
                });
            }
            d.prev = Some(cur);
        }
    }

    fn sample_perflib(&mut self, snap: &mut PdhSnapshot) {
        if self.perf_query.is_null() {
            return;
        }
        let mut needed: u32 = 0;
        let mut rc = unsafe {
            PerfQueryCounterData(
                self.perf_query,
                self.data_buf.as_mut_ptr(),
                self.data_buf.len() as u32,
                &mut needed,
            )
        };
        if rc == 8 /* ERROR_NOT_ENOUGH_MEMORY */ || rc == 234 /* ERROR_MORE_DATA */ {
            if needed > 0 && needed <= 1024 * 1024 {
                self.data_buf.resize(needed as usize + 2048, 0);
                rc = unsafe {
                    PerfQueryCounterData(
                        self.perf_query,
                        self.data_buf.as_mut_ptr(),
                        self.data_buf.len() as u32,
                        &mut needed,
                    )
                };
            }
        }
        if rc != 0 || needed < 48 {
            return;
        }

        let buf = &self.data_buf[..(needed as usize).min(self.data_buf.len())];
        let num_blocks = read_u32(buf, 4);
        let perf_100ns = read_i64(buf, 16);
        let dt_100ns = if self.prev_perf_100ns > 0 && perf_100ns > self.prev_perf_100ns {
            (perf_100ns - self.prev_perf_100ns) as f64
        } else {
            0.0
        };
        let dt_sec = dt_100ns / 10_000_000.0;
        self.prev_perf_100ns = perf_100ns;

        let mut cores_pct: Vec<((u32, u32), f32)> = Vec::new();
        let mut cores_mhz: Vec<((u32, u32), u32)> = Vec::new();
        let mut cores_parked: Vec<((u32, u32), bool)> = Vec::new();
        let mut core_pwrs: Vec<(u32, String, f32)> = Vec::new();

        let _ = self.pi_index;
        let _ = self.em_index;
        let mut off = 48usize; // sizeof(PERF_DATA_HEADER)
        for _b in 0..num_blocks {
            if off + 16 > buf.len() {
                break;
            }
            let status = read_u32(buf, off);
            let btype = read_u32(buf, off + 4);
            let bsz = read_u32(buf, off + 8) as usize;
            if bsz < 16 || off + bsz > buf.len() {
                break;
            }
            if status == 0 && btype == PERF_COUNTERSET {
                let mc_off = off + 16;
                if mc_off + 8 > off + bsz {
                    off += bsz;
                    continue;
                }
                let mc_sz = read_u32(buf, mc_off) as usize;
                let n_counters = read_u32(buf, mc_off + 4) as usize;
                if mc_off + mc_sz + 8 > off + bsz || mc_sz < 8 + n_counters * 4 {
                    off += bsz;
                    continue;
                }
                let mi_off = mc_off + mc_sz;
                let n_inst = read_u32(buf, mi_off + 4) as usize;
                let mut ip = mi_off + 8;

                let is_pi = n_counters >= 20;
                let is_em = n_counters == 4;

                for _ in 0..n_inst {
                    if ip + 8 > off + bsz {
                        break;
                    }
                    let isz = read_u32(buf, ip) as usize;
                    if isz < 8 || ip + isz > off + bsz {
                        break;
                    }
                    let inst_name = read_utf16_z(buf, ip + 8, isz - 8);
                    let mut dp = ip + isz;

                    if is_pi {
                        let mut cur = ProcPrev {
                            time_100ns: perf_100ns,
                            ..Default::default()
                        };
                        for c in 0..n_counters {
                            if dp + 8 > off + bsz {
                                break;
                            }
                            let cid = read_u32(buf, mc_off + 8 + c * 4);
                            let dsz = read_u32(buf, dp) as usize;
                            let tsz = read_u32(buf, dp + 4) as usize;
                            if tsz < 8 || dp + tsz > off + bsz {
                                break;
                            }
                            let val_i64 = if dsz >= 8 {
                                read_i64(buf, dp + 8)
                            } else if dsz >= 4 {
                                read_u32(buf, dp + 8) as i64
                            } else {
                                0
                            };
                            match cid {
                                0 => cur.proc_time = val_i64,
                                2 => cur.priv_time = val_i64,
                                3 => cur.interrupts = val_i64 as u64,
                                4 => cur.dpc_time = val_i64,
                                5 => cur.int_time = val_i64,
                                9 => cur.c1_time = val_i64,
                                10 => cur.c2_time = val_i64,
                                11 => cur.c3_time = val_i64,
                                16 => cur.parked = val_i64 != 0,
                                24 => cur.perf_num = val_i64,
                                25 => cur.perf_base = val_i64,
                                26 => cur.util_num = val_i64,
                                27 => cur.util_base = val_i64,
                                28 => cur.priv_util_num = val_i64,
                                29 => cur.priv_util_base = val_i64,
                                33 => cur.actual_freq_num = val_i64,
                                34 => cur.actual_freq_base = val_i64,
                                _ => {}
                            }
                            dp += tsz;
                        }

                        if let Some(prev) = self.prev_pi.insert(inst_name.clone(), cur) {
                            if dt_100ns > 0.0 {
                                let d_util_b = (cur.util_base as u32).wrapping_sub(prev.util_base as u32) as f64;
                                let util_pct = if d_util_b > 0.0 {
                                    (cur.util_num.wrapping_sub(prev.util_num) as f64 / d_util_b)
                                        .clamp(0.0, 100.0) as f32
                                } else {
                                    ((1.0 - cur.proc_time.wrapping_sub(prev.proc_time) as f64 / dt_100ns)
                                        * 100.0)
                                        .clamp(0.0, 100.0) as f32
                                };

                                let d_freq_b = (cur.actual_freq_base as u32)
                                    .wrapping_sub(prev.actual_freq_base as u32) as f64;
                                let mhz = if d_freq_b > 0.0 {
                                    (cur.actual_freq_num.wrapping_sub(prev.actual_freq_num) as f64 / d_freq_b)
                                        .max(0.0)
                                        .round() as u32
                                } else {
                                    0
                                };

                                if inst_name.eq_ignore_ascii_case("_Total") {
                                    snap.cpu_total_pct = util_pct;
                                    let d_pu_b = (cur.priv_util_base as u32)
                                        .wrapping_sub(prev.priv_util_base as u32) as f64;
                                    snap.cpu_kernel_pct = if d_pu_b > 0.0 {
                                        (cur.priv_util_num.wrapping_sub(prev.priv_util_num) as f64 / d_pu_b)
                                            .clamp(0.0, 100.0) as f32
                                    } else {
                                        (cur.priv_time.wrapping_sub(prev.priv_time) as f64 / dt_100ns * 100.0)
                                            .clamp(0.0, 100.0) as f32
                                    };
                                    let d_pf_b = (cur.perf_base as u32)
                                        .wrapping_sub(prev.perf_base as u32) as f64;
                                    if d_pf_b > 0.0 {
                                        snap.cpu_perf_pct =
                                            (cur.perf_num.wrapping_sub(prev.perf_num) as f64 / d_pf_b) as f32;
                                    }
                                    snap.cpu_interrupt_pct =
                                        (cur.int_time.wrapping_sub(prev.int_time) as f64 / dt_100ns * 100.0)
                                            .clamp(0.0, 100.0) as f32;
                                    snap.cpu_dpc_pct =
                                        (cur.dpc_time.wrapping_sub(prev.dpc_time) as f64 / dt_100ns * 100.0)
                                            .clamp(0.0, 100.0) as f32;
                                    snap.cpu_c1_pct =
                                        (cur.c1_time.wrapping_sub(prev.c1_time) as f64 / dt_100ns * 100.0)
                                            .clamp(0.0, 100.0) as f32;
                                    snap.cpu_c2_pct =
                                        (cur.c2_time.wrapping_sub(prev.c2_time) as f64 / dt_100ns * 100.0)
                                            .clamp(0.0, 100.0) as f32;
                                    snap.cpu_c3_pct =
                                        (cur.c3_time.wrapping_sub(prev.c3_time) as f64 / dt_100ns * 100.0)
                                            .clamp(0.0, 100.0) as f32;
                                    if dt_sec > 0.0 {
                                        snap.cpu_interrupts_per_sec =
                                            (cur.interrupts.wrapping_sub(prev.interrupts) as f64 / dt_sec)
                                                .max(0.0);
                                    }
                                } else if let Some(key) = parse_core_key(&inst_name) {
                                    cores_pct.push((key, util_pct));
                                    cores_mhz.push((key, mhz));
                                    cores_parked.push((key, cur.parked));
                                }
                            }
                        }
                    } else if is_em {
                        let mut cur = EnergyPrev::default();
                        for c in 0..n_counters {
                            if dp + 8 > off + bsz {
                                break;
                            }
                            let cid = read_u32(buf, mc_off + 8 + c * 4);
                            let dsz = read_u32(buf, dp) as usize;
                            let tsz = read_u32(buf, dp + 4) as usize;
                            if tsz < 8 || dp + tsz > off + bsz {
                                break;
                            }
                            let val_u64 = if dsz >= 8 {
                                read_u64(buf, dp + 8)
                            } else if dsz >= 4 {
                                read_u32(buf, dp + 8) as u64
                            } else {
                                0
                            };
                            match cid {
                                1 => cur.time_100ns = val_u64,
                                2 => cur.energy = val_u64,
                                3 => cur.power_num = val_u64 as i64,
                                4 => cur.power_base = val_u64 as i64,
                                _ => {}
                            }
                            dp += tsz;
                        }
                        if let Some(prev) = self.prev_em.insert(inst_name.clone(), cur) {
                            let d_pb = cur.power_base.wrapping_sub(prev.power_base) as f64;
                            let mw = if d_pb > 0.0 {
                                cur.power_num.wrapping_sub(prev.power_num) as f64 / d_pb
                            } else {
                                let d_t = cur.time_100ns.wrapping_sub(prev.time_100ns) as f64;
                                if d_t > 0.0 {
                                    cur.energy.wrapping_sub(prev.energy) as f64 / d_t / 100.0
                                } else {
                                    0.0
                                }
                            };
                            let watts = (mw / 1000.0) as f32;
                            if watts > 0.0 && watts < 2000.0 {
                                let lower = inst_name.to_ascii_lowercase();
                                if lower.contains("_pkg") {
                                    snap.cpu_package_power_w = Some(watts);
                                } else if let Some(pos) = lower.find("_core") {
                                    let rest = &lower[pos + 5..];
                                    let digits: String =
                                        rest.chars().take_while(|ch| ch.is_ascii_digit()).collect();
                                    if let Ok(cidx) = digits.parse::<u32>() {
                                        core_pwrs.push((cidx, format!("Core {}", cidx), watts));
                                    }
                                }
                            }
                        }
                    } else {
                        for _ in 0..n_counters {
                            if dp + 8 > off + bsz {
                                break;
                            }
                            let tsz = read_u32(buf, dp + 4) as usize;
                            if tsz < 8 {
                                break;
                            }
                            dp += tsz;
                        }
                    }
                    ip = dp;
                }
            }
            off += bsz;
        }

        cores_pct.sort_by_key(|(k, _)| *k);
        cores_mhz.sort_by_key(|(k, _)| *k);
        cores_parked.sort_by_key(|(k, _)| *k);
        core_pwrs.sort_by_key(|(idx, _, _)| *idx);
        snap.cores_pct = cores_pct.into_iter().map(|(_, v)| v).collect();
        snap.cores_mhz = cores_mhz.into_iter().map(|(_, v)| v).collect();
        snap.cores_parked = cores_parked.into_iter().map(|(_, v)| v).collect();
        snap.cpu_core_powers_w = core_pwrs.into_iter().map(|(_, lbl, w)| (lbl, w)).collect();
    }
}

impl Drop for PdhCollector {
    fn drop(&mut self) {
        unsafe {
            if !self.perf_query.is_null() {
                let _ = PerfCloseQueryHandle(self.perf_query);
                self.perf_query = std::ptr::null_mut();
            }
        }
    }
}
