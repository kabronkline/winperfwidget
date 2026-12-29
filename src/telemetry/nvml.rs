use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_uint, c_ulong, c_void};
use windows::core::w;
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

type NvmlReturn = c_int;
type NvmlDevice = *mut c_void;

const NVML_SUCCESS: NvmlReturn = 0;
const NVML_TEMPERATURE_GPU: c_uint = 0;
const NVML_TEMP_THRESHOLD_SHUTDOWN: c_uint = 0;
const NVML_TEMP_THRESHOLD_SLOWDOWN: c_uint = 1;
const NVML_CLOCK_GRAPHICS: c_uint = 0;
const NVML_CLOCK_MEM: c_uint = 2;
const NVML_PCIE_UTIL_TX_BYTES: c_uint = 0;
const NVML_PCIE_UTIL_RX_BYTES: c_uint = 1;
const NVML_FAN_SPEED_INFO_V1: u32 = (1 << 24) | 12;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct NvmlFanSpeedInfo {
    version: u32,
    fan: u32,
    speed: u32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct NvmlUtilization {
    gpu: c_uint,
    memory: c_uint,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct NvmlMemory {
    total: u64,
    free: u64,
    used: u64,
}

type FnNvmlInit = unsafe extern "C" fn() -> NvmlReturn;
type FnNvmlShutdown = unsafe extern "C" fn() -> NvmlReturn;
type FnNvmlDeviceGetCount = unsafe extern "C" fn(*mut c_uint) -> NvmlReturn;
type FnNvmlDeviceGetHandleByIndex = unsafe extern "C" fn(c_uint, *mut NvmlDevice) -> NvmlReturn;
type FnNvmlDeviceGetName = unsafe extern "C" fn(NvmlDevice, *mut c_char, c_uint) -> NvmlReturn;
type FnNvmlSystemGetDriverVersion = unsafe extern "C" fn(*mut c_char, c_uint) -> NvmlReturn;
type FnNvmlDeviceGetUtilizationRates = unsafe extern "C" fn(NvmlDevice, *mut NvmlUtilization) -> NvmlReturn;
type FnNvmlDeviceGetMemoryInfo = unsafe extern "C" fn(NvmlDevice, *mut NvmlMemory) -> NvmlReturn;
type FnNvmlDeviceGetTemperature = unsafe extern "C" fn(NvmlDevice, c_uint, *mut c_uint) -> NvmlReturn;
type FnNvmlDeviceGetPowerUsage = unsafe extern "C" fn(NvmlDevice, *mut c_uint) -> NvmlReturn;
type FnNvmlDeviceGetPowerManagementLimit = unsafe extern "C" fn(NvmlDevice, *mut c_uint) -> NvmlReturn;
type FnNvmlDeviceGetClockInfo = unsafe extern "C" fn(NvmlDevice, c_uint, *mut c_uint) -> NvmlReturn;
type FnNvmlDeviceGetFanSpeed = unsafe extern "C" fn(NvmlDevice, *mut c_uint) -> NvmlReturn;
type FnNvmlDeviceGetEncDecUtil = unsafe extern "C" fn(NvmlDevice, *mut c_uint, *mut c_uint) -> NvmlReturn;
type FnNvmlDeviceGetPcieThroughput = unsafe extern "C" fn(NvmlDevice, c_uint, *mut c_uint) -> NvmlReturn;
type FnNvmlDeviceGetPerformanceState = unsafe extern "C" fn(NvmlDevice, *mut c_uint) -> NvmlReturn;
type FnNvmlDeviceGetNumFans = unsafe extern "C" fn(NvmlDevice, *mut c_uint) -> NvmlReturn;
type FnNvmlDeviceGetFanSpeedRpm = unsafe extern "C" fn(NvmlDevice, *mut NvmlFanSpeedInfo) -> NvmlReturn;
type FnNvmlDeviceGetMaxClockInfo = unsafe extern "C" fn(NvmlDevice, c_uint, *mut c_uint) -> NvmlReturn;
type FnNvmlDeviceGetPcieInfo = unsafe extern "C" fn(NvmlDevice, *mut c_uint) -> NvmlReturn;
type FnNvmlDeviceGetTempThreshold = unsafe extern "C" fn(NvmlDevice, c_uint, *mut c_uint) -> NvmlReturn;
type FnNvmlDeviceGetThrottleReasons = unsafe extern "C" fn(NvmlDevice, *mut u64) -> NvmlReturn;

#[derive(Debug, Clone, Default)]
pub struct NvmlDeviceInfo {
    pub index: u32,
    pub name: String,
    pub driver_version: String,
    pub vram_total_bytes: u64,
}

/// What does not change while a window is open.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct NvmlLimits {
    pub driver_version: String,
    pub power_default_w: Option<f32>,
    pub power_limit_w: Option<f32>,
    pub temp_slowdown_c: Option<f32>,
    pub temp_shutdown_c: Option<f32>,
}

#[derive(Debug, Clone, Default)]
pub struct NvmlSample {
    pub index: u32,
    pub util_pct: f32,
    pub mem_ctrl_pct: f32,
    pub vram_used_bytes: u64,
    pub vram_total_bytes: u64,
    pub temp_c: Option<f32>,
    pub temp_slowdown_c: Option<f32>,
    pub temp_shutdown_c: Option<f32>,
    pub power_w: Option<f32>,
    pub power_limit_w: Option<f32>,
    pub core_clock_mhz: Option<u32>,
    pub mem_clock_mhz: Option<u32>,
    pub max_core_clock_mhz: Option<u32>,
    pub max_mem_clock_mhz: Option<u32>,
    pub fan_pct: Option<f32>,
    pub fan_rpm: Option<u32>,
    pub fan_count: Option<u32>,
    pub encoder_pct: Option<f32>,
    pub decoder_pct: Option<f32>,
    pub pcie_tx_kbps: Option<u64>,
    pub pcie_rx_kbps: Option<u64>,
    pub pcie_gen_cur: Option<u32>,
    pub pcie_gen_max: Option<u32>,
    pub pcie_width_cur: Option<u32>,
    pub pcie_width_max: Option<u32>,
    pub p_state: Option<String>,
    pub throttle_reasons: Vec<String>,
}

pub struct NvmlReader {
    module: HMODULE,
    shutdown: Option<FnNvmlShutdown>,
    devices: Vec<NvmlDevice>,
    infos: Vec<NvmlDeviceInfo>,
    get_util: Option<FnNvmlDeviceGetUtilizationRates>,
    get_mem: Option<FnNvmlDeviceGetMemoryInfo>,
    get_temp: Option<FnNvmlDeviceGetTemperature>,
    get_power: Option<FnNvmlDeviceGetPowerUsage>,
    get_power_limit: Option<FnNvmlDeviceGetPowerManagementLimit>,
    get_power_default: Option<FnNvmlDeviceGetPowerManagementLimit>,
    get_clock: Option<FnNvmlDeviceGetClockInfo>,
    get_fan: Option<FnNvmlDeviceGetFanSpeed>,
    get_enc: Option<FnNvmlDeviceGetEncDecUtil>,
    get_dec: Option<FnNvmlDeviceGetEncDecUtil>,
    get_pcie: Option<FnNvmlDeviceGetPcieThroughput>,
    get_pstate: Option<FnNvmlDeviceGetPerformanceState>,
    get_num_fans: Option<FnNvmlDeviceGetNumFans>,
    get_fan_rpm: Option<FnNvmlDeviceGetFanSpeedRpm>,
    get_max_clock: Option<FnNvmlDeviceGetMaxClockInfo>,
    get_pcie_gen_cur: Option<FnNvmlDeviceGetPcieInfo>,
    get_pcie_gen_max: Option<FnNvmlDeviceGetPcieInfo>,
    get_pcie_width_cur: Option<FnNvmlDeviceGetPcieInfo>,
    get_pcie_width_max: Option<FnNvmlDeviceGetPcieInfo>,
    get_temp_threshold: Option<FnNvmlDeviceGetTempThreshold>,
    get_throttle: Option<FnNvmlDeviceGetThrottleReasons>,
}

unsafe impl Send for NvmlReader {}

unsafe fn get_proc<T: Copy>(module: HMODULE, name: &str) -> Option<T> {
    let cname = CString::new(name).ok()?;
    let ptr = GetProcAddress(module, windows::core::PCSTR(cname.as_ptr() as *const u8))?;
    Some(std::mem::transmute_copy::<_, T>(&ptr))
}

impl NvmlReader {
    pub fn try_new() -> Option<Self> {
        unsafe {
            let module = LoadLibraryW(w!("nvml.dll")).ok()?;
            let init: Option<FnNvmlInit> = get_proc(module, "nvmlInit_v2")
                .or_else(|| get_proc(module, "nvmlInit"));
            let shutdown: Option<FnNvmlShutdown> = get_proc(module, "nvmlShutdown");
            let get_count: Option<FnNvmlDeviceGetCount> = get_proc(module, "nvmlDeviceGetCount_v2")
                .or_else(|| get_proc(module, "nvmlDeviceGetCount"));
            let get_handle: Option<FnNvmlDeviceGetHandleByIndex> =
                get_proc(module, "nvmlDeviceGetHandleByIndex_v2")
                    .or_else(|| get_proc(module, "nvmlDeviceGetHandleByIndex"));
            let get_name: Option<FnNvmlDeviceGetName> = get_proc(module, "nvmlDeviceGetName");
            let get_driver: Option<FnNvmlSystemGetDriverVersion> =
                get_proc(module, "nvmlSystemGetDriverVersion");

            let (init_fn, count_fn, handle_fn) = match (init, get_count, get_handle) {
                (Some(a), Some(b), Some(c)) => (a, b, c),
                _ => {
                    let _ = FreeLibrary(module);
                    return None;
                }
            };

            if init_fn() != NVML_SUCCESS {
                let _ = FreeLibrary(module);
                return None;
            }

            let mut count: c_uint = 0;
            if count_fn(&mut count) != NVML_SUCCESS || count == 0 {
                if let Some(s) = shutdown {
                    let _ = s();
                }
                let _ = FreeLibrary(module);
                return None;
            }

            let driver_version = if let Some(drv_fn) = get_driver {
                let mut buf = [0u8; 96];
                if drv_fn(buf.as_mut_ptr() as *mut c_char, buf.len() as c_uint) == NVML_SUCCESS {
                    CStr::from_ptr(buf.as_ptr() as *const c_char)
                        .to_string_lossy()
                        .trim()
                        .to_string()
                } else {
                    String::new()
                }
            } else {
                String::new()
            };

            let get_mem: Option<FnNvmlDeviceGetMemoryInfo> = get_proc(module, "nvmlDeviceGetMemoryInfo");
            let mut devices = Vec::new();
            let mut infos = Vec::new();

            for i in 0..count {
                let mut dev: NvmlDevice = std::ptr::null_mut();
                if handle_fn(i, &mut dev) != NVML_SUCCESS || dev.is_null() {
                    continue;
                }
                let name = if let Some(nf) = get_name {
                    let mut buf = [0u8; 128];
                    if nf(dev, buf.as_mut_ptr() as *mut c_char, buf.len() as c_uint) == NVML_SUCCESS {
                        CStr::from_ptr(buf.as_ptr() as *const c_char)
                            .to_string_lossy()
                            .trim()
                            .to_string()
                    } else {
                        format!("NVIDIA GPU {}", i)
                    }
                } else {
                    format!("NVIDIA GPU {}", i)
                };

                let mut vram_total = 0u64;
                if let Some(mf) = get_mem {
                    let mut mem = NvmlMemory::default();
                    if mf(dev, &mut mem) == NVML_SUCCESS {
                        vram_total = mem.total;
                    }
                }

                devices.push(dev);
                infos.push(NvmlDeviceInfo {
                    index: i,
                    name,
                    driver_version: driver_version.clone(),
                    vram_total_bytes: vram_total,
                });
            }

            if devices.is_empty() {
                if let Some(s) = shutdown {
                    let _ = s();
                }
                let _ = FreeLibrary(module);
                return None;
            }

            Some(Self {
                module,
                shutdown,
                devices,
                infos,
                get_util: get_proc(module, "nvmlDeviceGetUtilizationRates"),
                get_mem,
                get_temp: get_proc(module, "nvmlDeviceGetTemperature"),
                get_power: get_proc(module, "nvmlDeviceGetPowerUsage"),
                get_power_limit: get_proc(module, "nvmlDeviceGetPowerManagementLimit"),
                get_power_default: get_proc(module, "nvmlDeviceGetPowerManagementDefaultLimit"),
                get_clock: get_proc(module, "nvmlDeviceGetClockInfo"),
                get_fan: get_proc(module, "nvmlDeviceGetFanSpeed"),
                get_enc: get_proc(module, "nvmlDeviceGetEncoderUtilization"),
                get_dec: get_proc(module, "nvmlDeviceGetDecoderUtilization"),
                get_pcie: get_proc(module, "nvmlDeviceGetPcieThroughput"),
                get_pstate: get_proc(module, "nvmlDeviceGetPerformanceState"),
                get_num_fans: get_proc(module, "nvmlDeviceGetNumFans"),
                get_fan_rpm: get_proc(module, "nvmlDeviceGetFanSpeedRPM"),
                get_max_clock: get_proc(module, "nvmlDeviceGetMaxClockInfo"),
                get_pcie_gen_cur: get_proc(module, "nvmlDeviceGetCurrPcieLinkGeneration"),
                get_pcie_gen_max: get_proc(module, "nvmlDeviceGetMaxPcieLinkGeneration"),
                get_pcie_width_cur: get_proc(module, "nvmlDeviceGetCurrPcieLinkWidth"),
                get_pcie_width_max: get_proc(module, "nvmlDeviceGetMaxPcieLinkWidth"),
                get_temp_threshold: get_proc(module, "nvmlDeviceGetTemperatureThreshold"),
                get_throttle: get_proc(module, "nvmlDeviceGetCurrentClocksEventReasons")
                    .or_else(|| get_proc(module, "nvmlDeviceGetCurrentClocksThrottleReasons")),
            })
        }
    }

    pub fn device_infos(&self) -> &[NvmlDeviceInfo] {
        &self.infos
    }

    pub fn limits(&self) -> Vec<NvmlLimits> {
        let watts = |get: Option<FnNvmlDeviceGetPowerManagementLimit>, device| {
            let mut mw: c_uint = 0;
            get.filter(|f| unsafe { f(device, &mut mw) } == NVML_SUCCESS).map(|_| mw as f32 / 1000.0)
        };
        let threshold = |kind, device| {
            let mut c: c_uint = 0;
            self.get_temp_threshold.filter(|f| unsafe { f(device, kind, &mut c) } == NVML_SUCCESS).map(|_| c as f32)
        };
        let limits = self.devices.iter().zip(&self.infos).map(|(&device, info)| NvmlLimits {
            driver_version: info.driver_version.clone(),
            power_default_w: watts(self.get_power_default, device),
            power_limit_w: watts(self.get_power_limit, device),
            temp_slowdown_c: threshold(NVML_TEMP_THRESHOLD_SLOWDOWN, device),
            temp_shutdown_c: threshold(NVML_TEMP_THRESHOLD_SHUTDOWN, device),
        });
        limits.collect()
    }

    pub fn sample_all(&self) -> Vec<NvmlSample> {
        let mut out = Vec::with_capacity(self.devices.len());
        unsafe {
            for (idx, &dev) in self.devices.iter().enumerate() {
                let mut s = NvmlSample {
                    index: idx as u32,
                    vram_total_bytes: self.infos[idx].vram_total_bytes,
                    ..Default::default()
                };

                if let Some(f) = self.get_util {
                    let mut u = NvmlUtilization::default();
                    if f(dev, &mut u) == NVML_SUCCESS {
                        s.util_pct = (u.gpu as f32).clamp(0.0, 100.0);
                        s.mem_ctrl_pct = (u.memory as f32).clamp(0.0, 100.0);
                    }
                }
                if let Some(f) = self.get_mem {
                    let mut m = NvmlMemory::default();
                    if f(dev, &mut m) == NVML_SUCCESS {
                        s.vram_used_bytes = m.used;
                        s.vram_total_bytes = m.total;
                    }
                }
                if let Some(f) = self.get_temp {
                    let mut t: c_uint = 0;
                    if f(dev, NVML_TEMPERATURE_GPU, &mut t) == NVML_SUCCESS {
                        s.temp_c = Some(t as f32);
                    }
                }
                if let Some(f) = self.get_power {
                    let mut mw: c_uint = 0;
                    if f(dev, &mut mw) == NVML_SUCCESS {
                        s.power_w = Some(mw as f32 / 1000.0);
                    }
                }
                if let Some(f) = self.get_power_limit {
                    let mut mw: c_uint = 0;
                    if f(dev, &mut mw) == NVML_SUCCESS {
                        s.power_limit_w = Some(mw as f32 / 1000.0);
                    }
                }
                if let Some(f) = self.get_clock {
                    let mut mhz: c_uint = 0;
                    if f(dev, NVML_CLOCK_GRAPHICS, &mut mhz) == NVML_SUCCESS {
                        s.core_clock_mhz = Some(mhz);
                    }
                    let mut mmhz: c_uint = 0;
                    if f(dev, NVML_CLOCK_MEM, &mut mmhz) == NVML_SUCCESS {
                        s.mem_clock_mhz = Some(mmhz);
                    }
                }
                if let Some(f) = self.get_fan {
                    let mut fan: c_uint = 0;
                    if f(dev, &mut fan) == NVML_SUCCESS {
                        s.fan_pct = Some(fan as f32);
                    }
                }
                if let Some(f) = self.get_enc {
                    let mut util: c_uint = 0;
                    let mut period: c_uint = 0;
                    if f(dev, &mut util, &mut period) == NVML_SUCCESS {
                        s.encoder_pct = Some(util as f32);
                    }
                }
                if let Some(f) = self.get_dec {
                    let mut util: c_uint = 0;
                    let mut period: c_uint = 0;
                    if f(dev, &mut util, &mut period) == NVML_SUCCESS {
                        s.decoder_pct = Some(util as f32);
                    }
                }
                if let Some(f) = self.get_pcie {
                    let mut tx: c_uint = 0;
                    if f(dev, NVML_PCIE_UTIL_TX_BYTES, &mut tx) == NVML_SUCCESS {
                        s.pcie_tx_kbps = Some(tx as u64);
                    }
                    let mut rx: c_uint = 0;
                    if f(dev, NVML_PCIE_UTIL_RX_BYTES, &mut rx) == NVML_SUCCESS {
                        s.pcie_rx_kbps = Some(rx as u64);
                    }
                }
                if let Some(f) = self.get_pstate {
                    let mut ps: c_uint = 0;
                    if f(dev, &mut ps) == NVML_SUCCESS {
                        s.p_state = Some(format!("P{}", ps));
                    }
                }
                if let Some(f) = self.get_num_fans {
                    let mut n: c_uint = 0;
                    if f(dev, &mut n) == NVML_SUCCESS {
                        s.fan_count = Some(n);
                    }
                }
                if let Some(f) = self.get_fan_rpm {
                    let mut info = NvmlFanSpeedInfo {
                        version: NVML_FAN_SPEED_INFO_V1,
                        fan: 0,
                        speed: 0,
                    };
                    if f(dev, &mut info) == NVML_SUCCESS {
                        s.fan_rpm = Some(info.speed);
                    }
                }
                if let Some(f) = self.get_max_clock {
                    let mut mhz: c_uint = 0;
                    if f(dev, NVML_CLOCK_GRAPHICS, &mut mhz) == NVML_SUCCESS {
                        s.max_core_clock_mhz = Some(mhz);
                    }
                    let mut mmhz: c_uint = 0;
                    if f(dev, NVML_CLOCK_MEM, &mut mmhz) == NVML_SUCCESS {
                        s.max_mem_clock_mhz = Some(mmhz);
                    }
                }
                if let Some(f) = self.get_pcie_gen_cur {
                    let mut v: c_uint = 0;
                    if f(dev, &mut v) == NVML_SUCCESS {
                        s.pcie_gen_cur = Some(v);
                    }
                }
                if let Some(f) = self.get_pcie_gen_max {
                    let mut v: c_uint = 0;
                    if f(dev, &mut v) == NVML_SUCCESS {
                        s.pcie_gen_max = Some(v);
                    }
                }
                if let Some(f) = self.get_pcie_width_cur {
                    let mut v: c_uint = 0;
                    if f(dev, &mut v) == NVML_SUCCESS {
                        s.pcie_width_cur = Some(v);
                    }
                }
                if let Some(f) = self.get_pcie_width_max {
                    let mut v: c_uint = 0;
                    if f(dev, &mut v) == NVML_SUCCESS {
                        s.pcie_width_max = Some(v);
                    }
                }
                if let Some(f) = self.get_temp_threshold {
                    let mut v: c_uint = 0;
                    if f(dev, NVML_TEMP_THRESHOLD_SLOWDOWN, &mut v) == NVML_SUCCESS {
                        s.temp_slowdown_c = Some(v as f32);
                    }
                    let mut v2: c_uint = 0;
                    if f(dev, NVML_TEMP_THRESHOLD_SHUTDOWN, &mut v2) == NVML_SUCCESS {
                        s.temp_shutdown_c = Some(v2 as f32);
                    }
                }
                if let Some(f) = self.get_throttle {
                    let mut mask: u64 = 0;
                    if f(dev, &mut mask) == NVML_SUCCESS && mask != 0 {
                        let bits: &[(u64, &str)] = &[
                            (0x0001, "GPU Idle"),
                            (0x0004, "SW Power Cap"),
                            (0x0008, "HW Slowdown"),
                            (0x0020, "SW Thermal"),
                            (0x0040, "HW Thermal"),
                            (0x0080, "HW Power Brake"),
                            (0x0400, "Display Clock Setting"),
                        ];
                        for &(bit, label) in bits {
                            if (mask & bit) != 0 {
                                s.throttle_reasons.push(label.to_string());
                            }
                        }
                    }
                }
                out.push(s);
            }
        }
        let _ = c_ulong::MAX;
        out
    }
}

impl Drop for NvmlReader {
    fn drop(&mut self) {
        unsafe {
            if let Some(s) = self.shutdown {
                let _ = s();
            }
            let _ = FreeLibrary(self.module);
        }
    }
}
