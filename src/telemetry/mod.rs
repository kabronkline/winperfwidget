pub mod d3dkmt;
pub mod ext_sensors;
pub mod inventory;
pub mod network;
pub mod nvml;
pub mod pdh;
pub mod processes;
pub mod system_state;

use crate::model::{
    now_unix_ms, CpuSample, DiskSample, GpuSample, HardwareInventory, MemorySample, SensorCategory,
    SystemStateSample, TelemetrySample,
};
use d3dkmt::D3dkmtCollector;
use ext_sensors::ExternalSensorReader;
use network::NetworkTracker;
use nvml::NvmlReader;
use pdh::PdhCollector;
use processes::ProcessTracker;
use std::time::Duration;
use system_state::SystemStateReader;
use windows::Win32::System::ProcessStatus::{K32GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows::Win32::System::SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX};

pub struct TelemetryCollector {
    inventory: HardwareInventory,
    pdh: Option<PdhCollector>,
    d3dkmt: Option<D3dkmtCollector>,
    nvml: Option<NvmlReader>,
    net: NetworkTracker,
    procs: ProcessTracker,
    ext: ExternalSensorReader,
    system: SystemStateReader,
    always_on_nvml: bool,
}

impl TelemetryCollector {
    pub fn new(always_on_nvml: bool) -> Self {
        let d3dkmt = D3dkmtCollector::try_new();
        let d3dkmt_infos = d3dkmt.as_ref().map(|d| d.inventory()).unwrap_or_default();
        // Only load nvml.dll (~19 MB driver heap) in the resident daemon when explicitly opted in!
        let nvml = if always_on_nvml {
            NvmlReader::try_new()
        } else {
            None
        };
        let nvml_infos = nvml.as_ref().map(|r| r.device_infos()).unwrap_or(&[]);
        let inventory = inventory::collect_inventory(nvml_infos, &d3dkmt_infos);
        // Skip heavy PDH GPU Engine/Memory counters whenever D3DKMT handles GPUs directly.
        let pdh = PdhCollector::new(d3dkmt.is_none());
        let net = NetworkTracker::new(&inventory.network);
        let procs = ProcessTracker::new(inventory.cpu.logical_processors);
        let ext = ExternalSensorReader::new();
        Self {
            inventory,
            pdh,
            d3dkmt,
            nvml,
            net,
            procs,
            ext,
            system: SystemStateReader::new(),
            always_on_nvml,
        }
    }

    pub fn set_always_on_nvml(&mut self, enable: bool) {
        if self.always_on_nvml == enable {
            return;
        }
        self.always_on_nvml = enable;
        if enable {
            if self.nvml.is_none() {
                self.nvml = NvmlReader::try_new();
            }
        } else {
            self.nvml = None;
        }
    }

    pub fn inventory(&self) -> &HardwareInventory {
        &self.inventory
    }

    /// Waits for a change of the theme or taskbar settings; see [`SystemStateReader::wait_for_change`].
    pub fn wait_for_setting(&mut self, timeout: Duration) -> Option<SystemStateSample> {
        self.system.wait_for_change(timeout)
    }

    /// `live` is true while a window is attached: every value is then refreshed at full rate.
    /// Without a window, processes are only listed when `spike_due` says that one has to be named.
    pub fn sample(&mut self, live: bool, spike_due: impl FnOnce(&TelemetrySample) -> bool) -> TelemetrySample {
        let ts = now_unix_ms();
        let pdh_snap = self.pdh.as_mut().map(|p| p.sample()).unwrap_or_default();

        // Memory + kernel/process/thread/handle counts
        let mut memory = MemorySample::default();
        let mut processes = 0u32;
        let mut threads = 0u32;
        let mut handles = 0u32;

        unsafe {
            let mut ms = MEMORYSTATUSEX {
                dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
                ..Default::default()
            };
            if GlobalMemoryStatusEx(&mut ms).is_ok() {
                memory.total_bytes = ms.ullTotalPhys;
                memory.available_bytes = ms.ullAvailPhys;
                memory.used_bytes = ms.ullTotalPhys.saturating_sub(ms.ullAvailPhys);
                memory.used_pct = if ms.ullTotalPhys > 0 {
                    ((memory.used_bytes as f64 / ms.ullTotalPhys as f64) * 100.0) as f32
                } else {
                    0.0
                };
            }

            let mut pi = PERFORMANCE_INFORMATION {
                cb: std::mem::size_of::<PERFORMANCE_INFORMATION>() as u32,
                ..Default::default()
            };
            if K32GetPerformanceInfo(&mut pi, pi.cb).as_bool() {
                let page = pi.PageSize as u64;
                memory.commit_used_bytes = (pi.CommitTotal as u64) * page;
                memory.commit_limit_bytes = (pi.CommitLimit as u64) * page;
                memory.cached_bytes = (pi.SystemCache as u64) * page;
                memory.paged_pool_bytes = (pi.KernelPaged as u64) * page;
                memory.non_paged_pool_bytes = (pi.KernelNonpaged as u64) * page;
                processes = pi.ProcessCount;
                threads = pi.ThreadCount;
                handles = pi.HandleCount;
            }
        }

        // Hardware reserved memory (SMBIOS installed modules total - OS usable total)
        let installed: u64 = self.inventory.memory.modules.iter().map(|m| m.capacity_bytes).sum();
        if installed > memory.total_bytes {
            memory.hardware_reserved_bytes = installed - memory.total_bytes;
        }

        let uptime_sec = unsafe { GetTickCount64() / 1000 };

        let base_ghz = self.inventory.cpu.base_speed_ghz;
        let speed_ghz = if pdh_snap.cpu_perf_pct > 1.0 && base_ghz > 0.1 {
            base_ghz * (pdh_snap.cpu_perf_pct / 100.0)
        } else {
            base_ghz
        };

        let cpu = CpuSample {
            total_pct: pdh_snap.cpu_total_pct,
            kernel_pct: pdh_snap.cpu_kernel_pct,
            user_pct: (pdh_snap.cpu_total_pct - pdh_snap.cpu_kernel_pct).max(0.0),
            interrupt_pct: pdh_snap.cpu_interrupt_pct,
            dpc_pct: pdh_snap.cpu_dpc_pct,
            speed_ghz,
            cores_pct: pdh_snap.cores_pct,
            cores_mhz: pdh_snap.cores_mhz,
            cores_parked: pdh_snap.cores_parked,
            package_power_w: pdh_snap.cpu_package_power_w,
            core_powers_w: pdh_snap.cpu_core_powers_w,
            c1_pct: pdh_snap.cpu_c1_pct,
            c2_pct: pdh_snap.cpu_c2_pct,
            c3_pct: pdh_snap.cpu_c3_pct,
            interrupts_per_sec: pdh_snap.cpu_interrupts_per_sec,
            processes,
            threads,
            handles,
            uptime_sec,
        };

        let (ext_sensor_source, ext_sensors) = self.ext.sample();

        // Ensure every inventory disk has a sample entry (+ optional NVMe temp from elevated IOCTL or HWiNFO)
        let mut disks: Vec<DiskSample> = Vec::with_capacity(self.inventory.disks.len());
        for d in &self.inventory.disks {
            let mut ds = if let Some(found) = pdh_snap.disks.iter().find(|s| s.index == d.index) {
                found.clone()
            } else {
                DiskSample {
                    index: d.index,
                    ..Default::default()
                }
            };
            ds.temp_c = self.ext.try_read_nvme_temp_c(d.index).or_else(|| {
                let model_l = d.model.to_lowercase();
                ext_sensors
                    .iter()
                    .find(|e| {
                        e.category == SensorCategory::Temperature
                            && (e.device.to_lowercase().contains(&model_l)
                                || e.label.to_lowercase().contains("drive temperature"))
                    })
                    .map(|e| e.value as f32)
            });
            disks.push(ds);
        }

        let network = self.net.sample(&self.inventory.network);

        // GPU telemetry priority: D3DKMT (0 MB RAM) -> optional NVML overlay (if opted in) -> PDH fallback
        let d3d_samples = self.d3dkmt.as_mut().map(|d| d.sample_all(live)).unwrap_or_default();
        let nvml_samples = self.nvml.as_ref().map(|r| r.sample_all()).unwrap_or_default();
        let mut gpus = Vec::with_capacity(self.inventory.gpus.len());
        for g in &self.inventory.gpus {
            let d3d_opt = d3d_samples.iter().find(|s| s.index == g.index);
            let nv_opt = nvml_samples
                .iter()
                .find(|s| s.index == g.index)
                .or_else(|| if g.has_nvml { nvml_samples.first() } else { None });

            if let Some(nv) = nv_opt {
                let engines = d3d_opt
                    .map(|d| d.engines.clone())
                    .unwrap_or_else(|| pdh_snap.gpu_engines.clone());
                let shared = d3d_opt
                    .map(|d| d.shared_used_bytes)
                    .unwrap_or(pdh_snap.gpu_shared_used_bytes);
                gpus.push(GpuSample {
                    index: g.index,
                    util_pct: nv.util_pct,
                    mem_ctrl_pct: nv.mem_ctrl_pct,
                    vram_used_bytes: nv.vram_used_bytes,
                    vram_total_bytes: nv.vram_total_bytes.max(g.vram_total_bytes),
                    shared_used_bytes: shared,
                    temp_c: nv.temp_c,
                    temp_slowdown_c: nv.temp_slowdown_c,
                    temp_shutdown_c: nv.temp_shutdown_c,
                    power_w: nv.power_w,
                    power_pct: d3d_opt.and_then(|d| d.power_pct),
                    power_limit_w: nv.power_limit_w,
                    core_clock_mhz: nv.core_clock_mhz,
                    mem_clock_mhz: nv.mem_clock_mhz,
                    max_core_clock_mhz: nv.max_core_clock_mhz,
                    max_mem_clock_mhz: nv.max_mem_clock_mhz,
                    fan_pct: nv.fan_pct,
                    fan_rpm: nv.fan_rpm,
                    fan_count: nv.fan_count,
                    encoder_pct: nv.encoder_pct,
                    decoder_pct: nv.decoder_pct,
                    pcie_tx_kbps: nv.pcie_tx_kbps,
                    pcie_rx_kbps: nv.pcie_rx_kbps,
                    pcie_pct: None,
                    pcie_gen_cur: nv.pcie_gen_cur,
                    pcie_gen_max: nv.pcie_gen_max,
                    pcie_width_cur: nv.pcie_width_cur,
                    pcie_width_max: nv.pcie_width_max,
                    p_state: nv.p_state.clone(),
                    throttle_reasons: nv.throttle_reasons.clone(),
                    engines,
                });
            } else if let Some(ds) = d3d_opt {
                let mut merged = ds.clone();
                merged.index = g.index;
                if merged.vram_total_bytes == 0 {
                    merged.vram_total_bytes = g.vram_total_bytes;
                }
                gpus.push(merged);
            } else {
                let util = pdh_snap
                    .gpu_engines
                    .d3d_pct
                    .max(pdh_snap.gpu_engines.compute_pct)
                    .max(pdh_snap.gpu_engines.video_decode_pct);
                gpus.push(GpuSample {
                    index: g.index,
                    util_pct: util,
                    vram_used_bytes: pdh_snap.gpu_dedicated_used_bytes,
                    vram_total_bytes: g.vram_total_bytes,
                    shared_used_bytes: pdh_snap.gpu_shared_used_bytes,
                    engines: pdh_snap.gpu_engines.clone(),
                    ..Default::default()
                });
            }
        }

        let mut sample = TelemetrySample {
            ts,
            cpu,
            memory,
            disks,
            network,
            gpus,
            top_processes: Vec::new(),
            system: self.system.sample(),
            ext_sensors,
            ext_sensor_source,
        };
        let spike = spike_due(&sample);
        if live || spike {
            sample.top_processes = self.procs.sample(spike);
        }
        sample
    }
}
