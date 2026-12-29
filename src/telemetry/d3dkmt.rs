//! Ultra-lightweight inbox GPU telemetry via `gdi32.dll` (`D3DKMT*`).
//!
//! Uses zero extra DLLs and zero driver-side heap (~0 MB Private Bytes vs ~19 MB for `nvml.dll`),
//! while exposing temperature (0.1 °C), power %, memory clocks, fan RPM, VRAM usage, and per-engine
//! utilization (`3D`, `Copy`, `Video Decode`, `Video Encode`, `Compute`) on modern WDDM drivers.

use crate::model::{GpuEnginesSample, GpuInventory, GpuSample};
use std::ffi::c_void;
use std::time::Instant;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Luid {
    low_part: u32,
    high_part: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct D3dkmtAdapterInfo {
    h_adapter: u32,
    adapter_luid: Luid,
    num_of_sources: u32,
    present_move_regions_preferred: i32,
}

#[repr(C)]
struct D3dkmtEnumAdapters {
    num_adapters: u32,
    adapters: [D3dkmtAdapterInfo; 16],
}

#[repr(C)]
struct D3dkmtQueryAdapterInfo {
    h_adapter: u32,
    query_type: u32,
    private_driver_data: *mut c_void,
    private_driver_data_size: u32,
}

#[repr(C)]
struct D3dkmtCloseAdapter {
    h_adapter: u32,
}

#[repr(C)]
#[derive(Default)]
struct D3dkmtAdapterPerfData {
    physical_adapter_index: u32,
    memory_frequency: u64,
    max_memory_frequency: u64,
    max_memory_frequency_oc: u64,
    memory_bandwidth: u64,
    pcie_bandwidth: u64,
    fan_rpm: u32,
    power: u32,       // 0.1% units
    temperature: u32, // 0.1 °C units
    power_state_override: u8,
}

#[repr(C)]
#[derive(Default)]
struct D3dkmtNodePerfData {
    node_ordinal: u32,
    physical_adapter_index: u32,
    frequency: u64,
    max_frequency: u64,
    max_frequency_oc: u64,
    voltage: u32,
    voltage_max: u32,
    voltage_max_oc: u32,
    max_transition_latency: u64,
}

#[repr(C)]
#[derive(Default)]
struct D3dkmtAdapterPerfDataCaps {
    physical_adapter_index: u32,
    max_memory_bandwidth: u64,
    max_pcie_bandwidth: u64,
    max_fan_rpm: u32,
    temperature_max: u32,     // 0.1 °C units
    temperature_warning: u32, // 0.1 °C units
}

#[link(name = "gdi32")]
extern "system" {
    fn D3DKMTEnumAdapters(p_data: *mut D3dkmtEnumAdapters) -> i32;
    fn D3DKMTQueryAdapterInfo(p_data: *mut D3dkmtQueryAdapterInfo) -> i32;
    fn D3DKMTCloseAdapter(p_data: *mut D3dkmtCloseAdapter) -> i32;
    fn D3DKMTQueryStatistics(p_data: *mut u8) -> i32;
}

const KMTQAITYPE_ADAPTERREGISTRYINFO: u32 = 8;
const KMTQAITYPE_ADAPTERTYPE: u32 = 15;
const KMTQAITYPE_NODEMETADATA: u32 = 25;
const KMTQAITYPE_NODEPERFDATA: u32 = 61;
const KMTQAITYPE_ADAPTERPERFDATA: u32 = 62;
const KMTQAITYPE_ADAPTERPERFDATA_CAPS: u32 = 63;

const D3DKMT_QS_ADAPTER: u32 = 0;
const D3DKMT_QS_SEGMENT: u32 = 3;
const D3DKMT_QS_NODE: u32 = 5;
const D3DKMT_QS_SIZE: usize = 0x328; // Verified against d3dkmthk.h C_ASSERT
const D3DKMT_QS_TAIL_OFFSET: usize = 0x320; // QuerySegment / QueryNode offset

const DXGK_ENGINE_TYPE_3D: u32 = 1;
const DXGK_ENGINE_TYPE_VIDEO_DECODE: u32 = 2;
const DXGK_ENGINE_TYPE_VIDEO_ENCODE: u32 = 3;
const DXGK_ENGINE_TYPE_COPY: u32 = 6;

#[derive(Clone, Copy, PartialEq, Eq)]
enum EngineBucket {
    D3d,
    VideoDecode,
    VideoEncode,
    Copy,
    Other,
}

struct NodeState {
    ordinal: u32,
    bucket: EngineBucket,
    last_running_time: u64,
    last_poll: Instant,
    pct: f64,
}

/// `sizeof(D3DKMT_NODEMETADATA)`: the SDK packs this struct to 1 byte, and dxgkrnl rejects any
/// other size with STATUS_INVALID_PARAMETER.
const NODEMETADATA_SIZE: u32 = 78;
/// Engines queried in turn on each sample while no window is attached.
const ROTATING_NODES_PER_SAMPLE: usize = 2;

struct SegmentMeta {
    id: u32,
    is_dedicated: bool,
}

struct AdapterEntry {
    index: u32,
    h_adapter: u32,
    luid: Luid,
    info: GpuInventory,
    max_fan_rpm: u32,
    temp_max_c: Option<f32>,
    temp_warn_c: Option<f32>,
    segments: Vec<SegmentMeta>,
    nodes: Vec<NodeState>,
    /// Whose turn it is in the rotation over the other engines.
    next_idle_node: usize,
    qs_buf: Box<[u8; D3DKMT_QS_SIZE]>,
}

impl Drop for AdapterEntry {
    fn drop(&mut self) {
        unsafe {
            let mut c = D3dkmtCloseAdapter {
                h_adapter: self.h_adapter,
            };
            let _ = D3DKMTCloseAdapter(&mut c);
        }
    }
}

pub struct D3dkmtCollector {
    adapters: Vec<AdapterEntry>,
}

unsafe impl Send for D3dkmtCollector {}

fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

fn read_u64_le(buf: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
        buf[off + 4],
        buf[off + 5],
        buf[off + 6],
        buf[off + 7],
    ])
}

fn write_u32_le(buf: &mut [u8], off: usize, v: u32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

fn write_i32_le(buf: &mut [u8], off: usize, v: i32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

fn utf16_z_to_string(bytes: &[u8]) -> String {
    let mut u16s = Vec::new();
    for ch in bytes.chunks_exact(2) {
        let v = u16::from_le_bytes([ch[0], ch[1]]);
        if v == 0 {
            break;
        }
        u16s.push(v);
    }
    String::from_utf16_lossy(&u16s).trim().to_string()
}

fn infer_vendor(name: &str) -> String {
    let l = name.to_ascii_lowercase();
    if l.contains("nvidia") || l.contains("geforce") || l.contains("rtx") || l.contains("gtx") {
        "NVIDIA".to_string()
    } else if l.contains("amd") || l.contains("radeon") {
        "AMD".to_string()
    } else if l.contains("intel") || l.contains("arc") || l.contains("iris") || l.contains("uhd") {
        "Intel".to_string()
    } else {
        "GPU".to_string()
    }
}

impl D3dkmtCollector {
    pub fn try_new() -> Option<Self> {
        unsafe {
            let mut enum_data = D3dkmtEnumAdapters {
                num_adapters: 0,
                adapters: [D3dkmtAdapterInfo::default(); 16],
            };
            if D3DKMTEnumAdapters(&mut enum_data) != 0 || enum_data.num_adapters == 0 {
                return None;
            }

            let count = (enum_data.num_adapters as usize).min(16);
            let mut adapters = Vec::new();

            for i in 0..count {
                let raw = enum_data.adapters[i];
                let h = raw.h_adapter;

                // Filter out Microsoft Basic Render Driver (SoftwareDevice bit 2).
                let mut atype: u32 = 0;
                let mut qtype = D3dkmtQueryAdapterInfo {
                    h_adapter: h,
                    query_type: KMTQAITYPE_ADAPTERTYPE,
                    private_driver_data: &mut atype as *mut u32 as *mut c_void,
                    private_driver_data_size: 4,
                };
                if D3DKMTQueryAdapterInfo(&mut qtype) == 0 && (atype & (1 << 2)) != 0 {
                    let mut c = D3dkmtCloseAdapter { h_adapter: h };
                    let _ = D3DKMTCloseAdapter(&mut c);
                    continue;
                }

                // Read friendly adapter name from registry info (4 * 260 WCHARs = 2080 bytes).
                let mut reg_buf = vec![0u8; 260 * 2 * 4];
                let mut qreg = D3dkmtQueryAdapterInfo {
                    h_adapter: h,
                    query_type: KMTQAITYPE_ADAPTERREGISTRYINFO,
                    private_driver_data: reg_buf.as_mut_ptr() as *mut c_void,
                    private_driver_data_size: reg_buf.len() as u32,
                };
                let name = if D3DKMTQueryAdapterInfo(&mut qreg) == 0 {
                    let s = utf16_z_to_string(&reg_buf[..520]);
                    if s.is_empty() {
                        format!("GPU {}", adapters.len())
                    } else {
                        s
                    }
                } else {
                    let mut c = D3dkmtCloseAdapter { h_adapter: h };
                    let _ = D3DKMTCloseAdapter(&mut c);
                    continue;
                };

                // Query perf caps (MaxFanRPM, TemperatureMax).
                let mut caps = D3dkmtAdapterPerfDataCaps::default();
                let mut qcaps = D3dkmtQueryAdapterInfo {
                    h_adapter: h,
                    query_type: KMTQAITYPE_ADAPTERPERFDATA_CAPS,
                    private_driver_data: &mut caps as *mut _ as *mut c_void,
                    private_driver_data_size: std::mem::size_of::<D3dkmtAdapterPerfDataCaps>() as u32,
                };
                let (max_fan_rpm, temp_max_c, temp_warn_c) = if D3DKMTQueryAdapterInfo(&mut qcaps) == 0 {
                    (
                        caps.max_fan_rpm,
                        (caps.temperature_max > 0).then(|| caps.temperature_max as f32 / 10.0),
                        (caps.temperature_warning > 0).then(|| caps.temperature_warning as f32 / 10.0),
                    )
                } else {
                    (0, None, None)
                };

                // Query segment & node counts via D3DKMTQueryStatistics(ADAPTER).
                let mut qs_buf = Box::new([0u8; D3DKMT_QS_SIZE]);
                write_u32_le(&mut *qs_buf, 0, D3DKMT_QS_ADAPTER);
                write_u32_le(&mut *qs_buf, 4, raw.adapter_luid.low_part);
                write_i32_le(&mut *qs_buf, 8, raw.adapter_luid.high_part);
                let (nb_seg, node_count) = if D3DKMTQueryStatistics(qs_buf.as_mut_ptr()) == 0 {
                    (read_u32_le(&*qs_buf, 24), read_u32_le(&*qs_buf, 28))
                } else {
                    (0, 0)
                };

                // Identify dedicated VRAM vs aperture/system memory segments.
                // Layout inside D3DKMT_QUERYSTATISTICS_SEGMENT_INFORMATION (starts at offset 24):
                //   +0  CommitLimit (u64)
                //   +8  BytesCommitted (u64)
                //   +16 BytesResident (u64)
                //   +24 Memory (TotalBytesEvicted u64, AllocsCommitted u32, AllocsResident u32) = 16 bytes
                //   +40 Aperture (u32) -> offset 64 in outer struct
                //   +48 TotalBytesEvictedByPriority[5] = 40 bytes
                //   +88 SystemMemoryEndAddress (u64) -> offset 112
                //   +96 PowerFlags (u64) -> offset 120
                //   +104 SegmentProperties (u64: bit 0 = SystemMemory, bits 2..6 = SegmentType) -> offset 128
                let mut segments = Vec::with_capacity(nb_seg as usize);
                let mut vram_total_bytes = 0u64;
                for s in 0..nb_seg {
                    qs_buf.fill(0);
                    write_u32_le(&mut *qs_buf, 0, D3DKMT_QS_SEGMENT);
                    write_u32_le(&mut *qs_buf, 4, raw.adapter_luid.low_part);
                    write_i32_le(&mut *qs_buf, 8, raw.adapter_luid.high_part);
                    write_u32_le(&mut *qs_buf, D3DKMT_QS_TAIL_OFFSET, s);
                    if D3DKMTQueryStatistics(qs_buf.as_mut_ptr()) == 0 {
                        let commit_limit = read_u64_le(&*qs_buf, 24);
                        let aperture = read_u32_le(&*qs_buf, 64);
                        let seg_props = read_u64_le(&*qs_buf, 128);
                        let is_sysmem = (seg_props & 1) != 0;
                        let seg_type = ((seg_props >> 2) & 0xF) as u32; // 0=Aperture, 1=Memory, 2=SysMem
                        // On WDDM 3.1+, seg_type==1 means local VRAM; otherwise fall back to !aperture && !is_sysmem.
                        let is_dedicated = if seg_type == 1 {
                            true
                        } else if seg_type == 2 || is_sysmem {
                            false
                        } else {
                            aperture == 0
                        };
                        // Ignore bogus sentinel commit limits (> 256 TB)
                        if is_dedicated && commit_limit < (256u64 << 40) {
                            vram_total_bytes = vram_total_bytes.saturating_add(commit_limit);
                        }
                        segments.push(SegmentMeta {
                            id: s,
                            is_dedicated,
                        });
                    }
                }

                // Map GPU node ordinals to engine buckets & prime RunningTime baseline.
                let mut nodes = Vec::with_capacity(node_count as usize);
                for n in 0..node_count {
                    // D3DKMT_NODEMETADATA: NodeOrdinalAndAdapterIndex (u32), EngineType (u32),
                    // FriendlyName[32] (64 bytes), Flags (u32), GpuMmu (u8), IoMmu (u8) -> 78 bytes packed.
                    let mut meta_buf = [0u8; 96];
                    write_u32_le(&mut meta_buf, 0, n); // physical adapter 0 (hiword=0), node n (loword)
                    let mut qmeta = D3dkmtQueryAdapterInfo {
                        h_adapter: h,
                        query_type: KMTQAITYPE_NODEMETADATA,
                        private_driver_data: meta_buf.as_mut_ptr() as *mut c_void,
                        private_driver_data_size: NODEMETADATA_SIZE,
                    };
                    let engine_type = if D3DKMTQueryAdapterInfo(&mut qmeta) == 0 {
                        read_u32_le(&meta_buf, 4)
                    } else {
                        0
                    };
                    let fname = if engine_type == 0 {
                        utf16_z_to_string(&meta_buf[8..72]).to_ascii_lowercase()
                    } else {
                        String::new()
                    };
                    let bucket = match engine_type {
                        DXGK_ENGINE_TYPE_3D => EngineBucket::D3d,
                        DXGK_ENGINE_TYPE_VIDEO_DECODE => EngineBucket::VideoDecode,
                        DXGK_ENGINE_TYPE_VIDEO_ENCODE => EngineBucket::VideoEncode,
                        DXGK_ENGINE_TYPE_COPY => EngineBucket::Copy,
                        _ if fname.contains("compute") || fname.contains("cuda") => EngineBucket::Other,
                        _ => EngineBucket::Other,
                    };

                    qs_buf.fill(0);
                    write_u32_le(&mut *qs_buf, 0, D3DKMT_QS_NODE);
                    write_u32_le(&mut *qs_buf, 4, raw.adapter_luid.low_part);
                    write_i32_le(&mut *qs_buf, 8, raw.adapter_luid.high_part);
                    write_u32_le(&mut *qs_buf, D3DKMT_QS_TAIL_OFFSET, n);
                    let rt = if D3DKMTQueryStatistics(qs_buf.as_mut_ptr()) == 0 {
                        read_u64_le(&*qs_buf, 24)
                    } else {
                        0
                    };
                    nodes.push(NodeState {
                        ordinal: n,
                        bucket,
                        last_running_time: rt,
                        last_poll: Instant::now(),
                        pct: 0.0,
                    });
                }

                let idx = adapters.len() as u32;
                let vendor = infer_vendor(&name);
                let has_nvml = vendor == "NVIDIA";
                adapters.push(AdapterEntry {
                    index: idx,
                    h_adapter: h,
                    luid: raw.adapter_luid,
                    info: GpuInventory {
                        index: idx,
                        name,
                        driver_version: String::new(),
                        vram_total_bytes,
                        has_nvml,
                        vendor,
                    },
                    max_fan_rpm,
                    temp_max_c,
                    temp_warn_c,
                    segments,
                    nodes,
                    next_idle_node: 0,
                    qs_buf,
                });
            }

            if adapters.is_empty() {
                None
            } else {
                Some(Self { adapters })
            }
        }
    }

    pub fn inventory(&self) -> Vec<GpuInventory> {
        self.adapters.iter().map(|a| a.info.clone()).collect()
    }

    /// `live` queries every engine. Otherwise the 3D engine and the busiest one, which set the
    /// headline number, are queried each time and the rest take turns. RunningTime is cumulative, so
    /// an engine that waited reports its average since the last turn and no load is missed.
    pub fn sample_all(&mut self, live: bool) -> Vec<GpuSample> {
        let mut out = Vec::with_capacity(self.adapters.len());

        for a in &mut self.adapters {
            // 1. Live AdapterPerfData (0.1°C temp, 0.1% power, mem freq, fan RPM)
            let mut pd = D3dkmtAdapterPerfData::default();
            let mut qpd = D3dkmtQueryAdapterInfo {
                h_adapter: a.h_adapter,
                query_type: KMTQAITYPE_ADAPTERPERFDATA,
                private_driver_data: &mut pd as *mut _ as *mut c_void,
                private_driver_data_size: std::mem::size_of::<D3dkmtAdapterPerfData>() as u32,
            };
            let has_pd = unsafe { D3DKMTQueryAdapterInfo(&mut qpd) == 0 };

            let (temp_c, mem_clock_mhz, max_mem_clock_mhz, fan_rpm, fan_pct) = if has_pd {
                let temp = (pd.temperature > 0).then(|| pd.temperature as f32 / 10.0);
                let mc = (pd.memory_frequency > 0).then(|| (pd.memory_frequency / 1_000_000) as u32);
                let mmc = (pd.max_memory_frequency > 0)
                    .then(|| (pd.max_memory_frequency / 1_000_000) as u32);
                let frpm = Some(pd.fan_rpm);
                let fpct = if a.max_fan_rpm > 0 {
                    Some((pd.fan_rpm as f32 / a.max_fan_rpm as f32 * 100.0).clamp(0.0, 100.0))
                } else {
                    None
                };
                (temp, mc, mmc, frpm, fpct)
            } else {
                (None, None, None, None, None)
            };

            // Only a window shows the core clock.
            let mut node = D3dkmtNodePerfData {
                node_ordinal: a.nodes.iter().find(|n| n.bucket == EngineBucket::D3d).map_or(0, |n| n.ordinal),
                ..Default::default()
            };
            if live {
                let mut query = D3dkmtQueryAdapterInfo {
                    h_adapter: a.h_adapter,
                    query_type: KMTQAITYPE_NODEPERFDATA,
                    private_driver_data: &mut node as *mut _ as *mut c_void,
                    private_driver_data_size: std::mem::size_of::<D3dkmtNodePerfData>() as u32,
                };
                if unsafe { D3DKMTQueryAdapterInfo(&mut query) } != 0 {
                    node = D3dkmtNodePerfData::default();
                }
            }
            let mhz = |hz: u64| (hz > 0).then_some((hz / 1_000_000) as u32);

            // 2. VRAM usage across dedicated / shared segments
            let mut vram_used = 0u64;
            let mut vram_total = a.info.vram_total_bytes;
            let mut shared_used = 0u64;
            let mut ded_total_acc = 0u64;
            for seg in &a.segments {
                a.qs_buf.fill(0);
                write_u32_le(&mut *a.qs_buf, 0, D3DKMT_QS_SEGMENT);
                write_u32_le(&mut *a.qs_buf, 4, a.luid.low_part);
                write_i32_le(&mut *a.qs_buf, 8, a.luid.high_part);
                write_u32_le(&mut *a.qs_buf, D3DKMT_QS_TAIL_OFFSET, seg.id);
                if unsafe { D3DKMTQueryStatistics(a.qs_buf.as_mut_ptr()) == 0 } {
                    let commit_limit = read_u64_le(&*a.qs_buf, 24);
                    // The value that Task Manager shows. What is committed can be much less.
                    let bytes_resident = read_u64_le(&*a.qs_buf, 40);
                    if bytes_resident < (256u64 << 40) {
                        if seg.is_dedicated {
                            vram_used = vram_used.saturating_add(bytes_resident);
                            if commit_limit < (256u64 << 40) {
                                ded_total_acc = ded_total_acc.saturating_add(commit_limit);
                            }
                        } else {
                            shared_used = shared_used.saturating_add(bytes_resident);
                        }
                    }
                }
            }
            if ded_total_acc > 0 {
                vram_total = ded_total_acc;
            }

            // 3. Per-engine utilization from RunningTime deltas
            let mut d3d = 0.0f64;
            let mut copy = 0.0f64;
            let mut vdec = 0.0f64;
            let mut venc = 0.0f64;
            let mut comp = 0.0f64;
            let mut turns = ROTATING_NODES_PER_SAMPLE;
            let count = a.nodes.len();
            let busiest = (0..count)
                .max_by(|&x, &y| a.nodes[x].pct.total_cmp(&a.nodes[y].pct))
                .filter(|&n| a.nodes[n].pct > 0.0);
            let start = a.next_idle_node;
            for i in 0..count {
                let n = (start + i) % count;
                let node = &mut a.nodes[n];
                if !live && Some(n) != busiest && node.bucket != EngineBucket::D3d {
                    if turns == 0 {
                        continue;
                    }
                    turns -= 1;
                    a.next_idle_node = (n + 1) % count;
                }
                a.qs_buf.fill(0);
                write_u32_le(&mut *a.qs_buf, 0, D3DKMT_QS_NODE);
                write_u32_le(&mut *a.qs_buf, 4, a.luid.low_part);
                write_i32_le(&mut *a.qs_buf, 8, a.luid.high_part);
                write_u32_le(&mut *a.qs_buf, D3DKMT_QS_TAIL_OFFSET, node.ordinal);
                if unsafe { D3DKMTQueryStatistics(a.qs_buf.as_mut_ptr()) == 0 } {
                    let rt = read_u64_le(&*a.qs_buf, 24);
                    let now = Instant::now();
                    let dt_100ns = now.duration_since(node.last_poll).as_nanos().max(1_000_000) as f64 / 100.0;
                    let delta = rt.saturating_sub(node.last_running_time) as f64;
                    node.last_running_time = rt;
                    node.last_poll = now;
                    node.pct = (delta * 100.0 / dt_100ns).clamp(0.0, 100.0);
                } else {
                    // The driver was reset or the GPU was removed: do not keep showing the old load.
                    node.pct = 0.0;
                }
            }
            for node in &a.nodes {
                match node.bucket {
                    EngineBucket::D3d => d3d += node.pct,
                    EngineBucket::VideoDecode => vdec += node.pct,
                    EngineBucket::VideoEncode => venc += node.pct,
                    EngineBucket::Copy => copy += node.pct,
                    EngineBucket::Other => comp += node.pct,
                }
            }

            let engines = GpuEnginesSample {
                d3d_pct: (d3d as f32).clamp(0.0, 100.0),
                copy_pct: (copy as f32).clamp(0.0, 100.0),
                video_decode_pct: (vdec as f32).clamp(0.0, 100.0),
                video_encode_pct: (venc as f32).clamp(0.0, 100.0),
                compute_pct: (comp as f32).clamp(0.0, 100.0),
            };
            let util_pct = engines
                .d3d_pct
                .max(engines.copy_pct)
                .max(engines.video_decode_pct)
                .max(engines.video_encode_pct)
                .max(engines.compute_pct);

            out.push(GpuSample {
                index: a.index,
                util_pct,
                mem_ctrl_pct: 0.0,
                vram_used_bytes: vram_used,
                vram_total_bytes: vram_total,
                shared_used_bytes: shared_used,
                temp_c,
                temp_slowdown_c: a.temp_warn_c.or(a.temp_max_c),
                temp_shutdown_c: a.temp_max_c,
                power_w: None,
                power_pct: (pd.power > 0).then_some(pd.power as f32 / 10.0),
                power_limit_w: None,
                core_clock_mhz: mhz(node.frequency),
                mem_clock_mhz,
                max_core_clock_mhz: mhz(node.max_frequency),
                max_mem_clock_mhz,
                fan_pct,
                fan_rpm,
                fan_count: None,
                encoder_pct: Some(engines.video_encode_pct),
                decoder_pct: Some(engines.video_decode_pct),
                pcie_tx_kbps: None,
                pcie_rx_kbps: None,
                pcie_pct: None,
                pcie_gen_cur: None,
                pcie_gen_max: None,
                pcie_width_cur: None,
                pcie_width_max: None,
                p_state: None,
                throttle_reasons: Vec::new(),
                engines,
            });
        }
        out
    }
}
