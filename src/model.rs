use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HardwareInventory {
    pub cpu: CpuInventory,
    pub memory: MemoryInventory,
    pub disks: Vec<DiskInventory>,
    pub network: Vec<NetworkInventory>,
    pub gpus: Vec<GpuInventory>,
    pub os: OsInventory,
    #[serde(default)]
    pub firmware: FirmwareInventory,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FirmwareInventory {
    pub bios_vendor: String,
    pub bios_version: String,
    pub bios_date: String,
    pub uefi_supported: bool,
    pub secure_boot_enabled: Option<bool>,
    pub uefi_post_time_ms: Option<u32>,
    pub board_manufacturer: String,
    pub board_product: String,
    pub board_version: String,
    pub cpu_socket: String,
    pub cpu_ext_clock_mhz: u32,
    pub tpm_present: bool,
    pub tpm_description: String,
    pub acpi_tables: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CpuInventory {
    pub name: String,
    pub base_speed_ghz: f32,
    pub sockets: u32,
    pub cores: u32,
    pub logical_processors: u32,
    pub virtualization: bool,
    pub l1_cache_kb: u32,
    pub l2_cache_kb: u32,
    pub l3_cache_kb: u32,
    pub architecture: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MemoryInventory {
    pub total_bytes: u64,
    pub speed_mts: u32,
    pub slots_used: u32,
    pub slots_total: u32,
    pub form_factor: String,
    pub modules: Vec<MemoryModuleInfo>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MemoryModuleInfo {
    pub capacity_bytes: u64,
    pub speed_mts: u32,
    pub locator: String,
    pub manufacturer: String,
    #[serde(default)]
    pub part_number: String,
    #[serde(default)]
    pub voltage_mv: u16,
    #[serde(default)]
    pub memory_type: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiskInventory {
    pub index: u32,
    pub model: String,
    pub interface_type: String,
    pub media_type: String,
    pub size_bytes: u64,
    pub drive_letters: Vec<String>,
    pub volumes: Vec<VolumeInfo>,
}

impl DiskInventory {
    pub fn display_title(&self) -> String {
        if self.drive_letters.is_empty() {
            format!("Disk {}", self.index)
        } else {
            format!("Disk {} ({})", self.index, self.drive_letters.join(" "))
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VolumeInfo {
    pub letter: String,
    pub label: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NetworkInventory {
    pub id: String,
    pub name: String,
    pub description: String,
    pub adapter_type: String,
    pub link_speed_bps: u64,
    pub ipv4: String,
    pub ipv6: String,
    pub mac: String,
    pub is_up: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GpuInventory {
    pub index: u32,
    pub name: String,
    pub driver_version: String,
    pub vram_total_bytes: u64,
    pub has_nvml: bool,
    pub vendor: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OsInventory {
    pub caption: String,
    pub version: String,
    pub build: String,
    pub hostname: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SensorCategory {
    Temperature,
    Fan,
    Voltage,
    Power,
    Clock,
    Other,
}

impl Default for SensorCategory {
    fn default() -> Self {
        Self::Other
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExternalSensorReading {
    pub source: String,
    pub device: String,
    pub label: String,
    pub category: SensorCategory,
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub unit: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TelemetrySample {
    pub ts: u64,
    pub cpu: CpuSample,
    pub memory: MemorySample,
    pub disks: Vec<DiskSample>,
    pub network: Vec<NetworkSample>,
    pub gpus: Vec<GpuSample>,
    pub top_processes: Vec<ProcessSample>,
    pub system: SystemStateSample,
    #[serde(default)]
    pub ext_sensors: Vec<ExternalSensorReading>,
    #[serde(default)]
    pub ext_sensor_source: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CpuSample {
    pub total_pct: f32,
    pub kernel_pct: f32,
    pub user_pct: f32,
    pub interrupt_pct: f32,
    pub dpc_pct: f32,
    pub speed_ghz: f32,
    pub cores_pct: Vec<f32>,
    #[serde(default)]
    pub cores_mhz: Vec<u32>,
    #[serde(default)]
    pub cores_parked: Vec<bool>,
    #[serde(default)]
    pub package_power_w: Option<f32>,
    #[serde(default)]
    pub core_powers_w: Vec<(String, f32)>,
    #[serde(default)]
    pub c1_pct: f32,
    #[serde(default)]
    pub c2_pct: f32,
    #[serde(default)]
    pub c3_pct: f32,
    #[serde(default)]
    pub interrupts_per_sec: f64,
    pub processes: u32,
    pub threads: u32,
    pub handles: u32,
    pub uptime_sec: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MemorySample {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub used_pct: f32,
    pub commit_used_bytes: u64,
    pub commit_limit_bytes: u64,
    pub cached_bytes: u64,
    pub modified_bytes: u64,
    pub paged_pool_bytes: u64,
    pub non_paged_pool_bytes: u64,
    pub hardware_reserved_bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiskSample {
    pub index: u32,
    pub active_pct: f32,
    pub read_bps: f64,
    pub write_bps: f64,
    pub read_iops: f64,
    pub write_iops: f64,
    pub avg_response_ms: f32,
    pub queue_length: f32,
    #[serde(default)]
    pub temp_c: Option<f32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NetworkSample {
    pub id: String,
    pub send_bps: f64,
    pub recv_bps: f64,
    pub total_sent_bytes: u64,
    pub total_recv_bytes: u64,
    pub packets_per_sec: f64,
    pub errors: u64,
    pub is_up: bool,
    pub link_speed_bps: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GpuSample {
    pub index: u32,
    pub util_pct: f32,
    pub mem_ctrl_pct: f32,
    pub vram_used_bytes: u64,
    pub vram_total_bytes: u64,
    pub shared_used_bytes: u64,
    pub temp_c: Option<f32>,
    #[serde(default)]
    pub temp_slowdown_c: Option<f32>,
    #[serde(default)]
    pub temp_shutdown_c: Option<f32>,
    pub power_w: Option<f32>,
    /// Share of the power that the card is made for. Windows knows it for every maker.
    #[serde(default)]
    pub power_pct: Option<f32>,
    pub power_limit_w: Option<f32>,
    pub core_clock_mhz: Option<u32>,
    pub mem_clock_mhz: Option<u32>,
    #[serde(default)]
    pub max_core_clock_mhz: Option<u32>,
    #[serde(default)]
    pub max_mem_clock_mhz: Option<u32>,
    pub fan_pct: Option<f32>,
    #[serde(default)]
    pub fan_rpm: Option<u32>,
    #[serde(default)]
    pub fan_count: Option<u32>,
    pub encoder_pct: Option<f32>,
    pub decoder_pct: Option<f32>,
    pub pcie_tx_kbps: Option<u64>,
    pub pcie_rx_kbps: Option<u64>,
    /// Load of the link to the card.
    #[serde(default)]
    pub pcie_pct: Option<f32>,
    #[serde(default)]
    pub pcie_gen_cur: Option<u32>,
    #[serde(default)]
    pub pcie_gen_max: Option<u32>,
    #[serde(default)]
    pub pcie_width_cur: Option<u32>,
    #[serde(default)]
    pub pcie_width_max: Option<u32>,
    pub p_state: Option<String>,
    #[serde(default)]
    pub throttle_reasons: Vec<String>,
    pub engines: GpuEnginesSample,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GpuEnginesSample {
    pub d3d_pct: f32,
    pub copy_pct: f32,
    pub video_decode_pct: f32,
    pub video_encode_pct: f32,
    pub compute_pct: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProcessSample {
    pub pid: u32,
    pub name: String,
    pub cpu_pct: f32,
    pub mem_bytes: u64,
    pub io_read_bps: f64,
    pub io_write_bps: f64,
    pub threads: u32,
    pub handles: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BatteryStatus {
    pub present: bool,
    pub ac_online: bool,
    pub charging: bool,
    pub percent: Option<u8>,
    pub remaining_sec: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SystemStateSample {
    pub is_fullscreen: bool,
    pub system_light_theme: bool,
    pub apps_light_theme: bool,
    pub enable_transparency: bool,
    pub shell_color_prevalence: bool,
    pub titlebar_color_prevalence: bool,
    /// Whether the taskbar shows the Widgets button, which has the weather on it.
    pub widgets_button: bool,
    pub accent_rgb: [u8; 3],
    pub accent_light_rgb: [u8; 3],
    pub accent_dark_rgb: [u8; 3],
    pub windows_theme_name: String,
    pub battery: BatteryStatus,
}

impl Default for SystemStateSample {
    fn default() -> Self {
        Self {
            is_fullscreen: false,
            system_light_theme: false,
            apps_light_theme: true,
            enable_transparency: true,
            shell_color_prevalence: false,
            titlebar_color_prevalence: false,
            widgets_button: true,
            accent_rgb: [0, 120, 212],
            accent_light_rgb: [96, 165, 250],
            accent_dark_rgb: [0, 90, 158],
            windows_theme_name: "Windows Default".to_string(),
            battery: BatteryStatus::default(),
        }
    }
}

/// Compact multi-resolution history point (supports both raw 1s and bucketed 10s/60s with min/max envelopes).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HistoryPoint {
    pub ts: u64,
    pub samples: u32,
    pub cpu_pct: f32,
    pub cpu_min: f32,
    pub cpu_max: f32,
    pub cpu_kernel_pct: f32,
    pub cpu_int_pct: f32,
    pub cpu_dpc_pct: f32,
    pub cpu_ghz: f32,
    #[serde(default)]
    pub cpu_power_w: Option<f32>,
    #[serde(default)]
    pub cores_pct: Vec<f32>,
    pub mem_pct: f32,
    pub mem_min: f32,
    pub mem_max: f32,
    pub mem_used_bytes: u64,
    pub mem_commit_bytes: u64,
    pub mem_cached_bytes: u64,
    pub gpu_pct: f32,
    pub gpu_min: f32,
    pub gpu_max: f32,
    pub gpu_mem_ctrl_pct: f32,
    pub gpu_temp_c: Option<f32>,
    pub gpu_power_w: Option<f32>,
    pub gpu_vram_bytes: u64,
    pub gpu_core_mhz: Option<u32>,
    pub gpu_mem_mhz: Option<u32>,
    pub gpu_fan_pct: Option<f32>,
    #[serde(default)]
    pub gpu_fan_rpm: Option<u32>,
    pub gpu_d3d_pct: f32,
    pub gpu_copy_pct: f32,
    pub gpu_vdec_pct: f32,
    pub gpu_venc_pct: f32,
    pub gpu_compute_pct: f32,
    pub disk_active_pct: Vec<(u32, f32)>,
    pub disk_read_bps: Vec<(u32, f64)>,
    pub disk_write_bps: Vec<(u32, f64)>,
    pub disk_iops: Vec<(u32, f64)>,
    pub disk_resp_ms: Vec<(u32, f32)>,
    pub net_recv_bps: f64,
    pub net_send_bps: f64,
    pub net_packets_ps: f64,
    pub net_adapters: Vec<(String, f64, f64)>,
}

impl HistoryPoint {
    pub fn from_sample(s: &TelemetrySample) -> Self {
        let gpu0 = s.gpus.first();
        let (net_recv, net_send, net_pkts) = s.network.iter().fold((0.0, 0.0, 0.0), |acc, n| {
            (acc.0 + n.recv_bps, acc.1 + n.send_bps, acc.2 + n.packets_per_sec)
        });
        Self {
            ts: s.ts,
            samples: 1,
            cpu_pct: s.cpu.total_pct,
            cpu_min: s.cpu.total_pct,
            cpu_max: s.cpu.total_pct,
            cpu_kernel_pct: s.cpu.kernel_pct,
            cpu_int_pct: s.cpu.interrupt_pct,
            cpu_dpc_pct: s.cpu.dpc_pct,
            cpu_ghz: s.cpu.speed_ghz,
            cpu_power_w: s.cpu.package_power_w,
            cores_pct: s.cpu.cores_pct.clone(),
            mem_pct: s.memory.used_pct,
            mem_min: s.memory.used_pct,
            mem_max: s.memory.used_pct,
            mem_used_bytes: s.memory.used_bytes,
            mem_commit_bytes: s.memory.commit_used_bytes,
            mem_cached_bytes: s.memory.cached_bytes,
            gpu_pct: gpu0.map(|g| g.util_pct).unwrap_or(0.0),
            gpu_min: gpu0.map(|g| g.util_pct).unwrap_or(0.0),
            gpu_max: gpu0.map(|g| g.util_pct).unwrap_or(0.0),
            gpu_mem_ctrl_pct: gpu0.map(|g| g.mem_ctrl_pct).unwrap_or(0.0),
            gpu_temp_c: gpu0.and_then(|g| g.temp_c),
            gpu_power_w: gpu0.and_then(|g| g.power_w),
            gpu_vram_bytes: gpu0.map(|g| g.vram_used_bytes).unwrap_or(0),
            gpu_core_mhz: gpu0.and_then(|g| g.core_clock_mhz),
            gpu_mem_mhz: gpu0.and_then(|g| g.mem_clock_mhz),
            gpu_fan_pct: gpu0.and_then(|g| g.fan_pct),
            gpu_fan_rpm: gpu0.and_then(|g| g.fan_rpm),
            gpu_d3d_pct: gpu0.map(|g| g.engines.d3d_pct).unwrap_or(0.0),
            gpu_copy_pct: gpu0.map(|g| g.engines.copy_pct).unwrap_or(0.0),
            gpu_vdec_pct: gpu0.map(|g| g.engines.video_decode_pct).unwrap_or(0.0),
            gpu_venc_pct: gpu0.map(|g| g.engines.video_encode_pct).unwrap_or(0.0),
            gpu_compute_pct: gpu0.map(|g| g.engines.compute_pct).unwrap_or(0.0),
            disk_active_pct: s.disks.iter().map(|d| (d.index, d.active_pct)).collect(),
            disk_read_bps: s.disks.iter().map(|d| (d.index, d.read_bps)).collect(),
            disk_write_bps: s.disks.iter().map(|d| (d.index, d.write_bps)).collect(),
            disk_iops: s.disks.iter().map(|d| (d.index, d.read_iops + d.write_iops)).collect(),
            disk_resp_ms: s.disks.iter().map(|d| (d.index, d.avg_response_ms)).collect(),
            net_recv_bps: net_recv,
            net_send_bps: net_send,
            net_packets_ps: net_pkts,
            net_adapters: s.network.iter().map(|n| (n.id.clone(), n.recv_bps, n.send_bps)).collect(),
        }
    }

    pub fn disk_active(&self, index: u32) -> f32 {
        self.disk_active_pct
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, v)| *v)
            .unwrap_or(0.0)
    }

    pub fn disk_read(&self, index: u32) -> f64 {
        self.disk_read_bps
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, v)| *v)
            .unwrap_or(0.0)
    }

    pub fn disk_write(&self, index: u32) -> f64 {
        self.disk_write_bps
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, v)| *v)
            .unwrap_or(0.0)
    }

    pub fn disk_iops_for(&self, index: u32) -> f64 {
        self.disk_iops
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, v)| *v)
            .unwrap_or(0.0)
    }

    pub fn disk_resp_for(&self, index: u32) -> f32 {
        self.disk_resp_ms
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, v)| *v)
            .unwrap_or(0.0)
    }

    pub fn net_for(&self, id: &str) -> (f64, f64) {
        self.net_adapters
            .iter()
            .find(|(k, _, _)| k == id)
            .map(|(_, r, s)| (*r, *s))
            .unwrap_or((0.0, 0.0))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HistoryRange {
    M1,
    M5,
    M15,
    H1,
    H6,
    H24,
    D7,
}

impl Default for HistoryRange {
    fn default() -> Self {
        Self::M1
    }
}

impl HistoryRange {
    pub const ALL: [HistoryRange; 7] = [
        HistoryRange::M1,
        HistoryRange::M5,
        HistoryRange::M15,
        HistoryRange::H1,
        HistoryRange::H6,
        HistoryRange::H24,
        HistoryRange::D7,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::M1 => "1m",
            Self::M5 => "5m",
            Self::M15 => "15m",
            Self::H1 => "1h",
            Self::H6 => "6h",
            Self::H24 => "24h",
            Self::D7 => "7d",
        }
    }

    pub fn duration_ms(self) -> u64 {
        match self {
            Self::M1 => 60_000,
            Self::M5 => 5 * 60_000,
            Self::M15 => 15 * 60_000,
            Self::H1 => 60 * 60_000,
            Self::H6 => 6 * 60 * 60_000,
            Self::H24 => 24 * 60 * 60_000,
            Self::D7 => 7 * 24 * 60 * 60_000,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MetricStats {
    pub cur: f64,
    pub min: f64,
    pub avg: f64,
    pub max: f64,
    pub p95: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpikeSeverity {
    Warning,
    Critical,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpikeEvent {
    pub id: u64,
    pub ts: u64,
    pub subsystem: String,
    pub metric: String,
    pub label: String,
    pub value: f32,
    pub threshold: f32,
    pub severity: SpikeSeverity,
    pub top_process: String,
    pub top_pid: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HistoryQueryResult {
    pub range: HistoryRange,
    pub tier: String,
    pub from_ts: u64,
    pub to_ts: u64,
    pub points: Vec<HistoryPoint>,
    pub spikes: Vec<SpikeEvent>,
    pub cpu_stats: MetricStats,
    pub mem_stats: MetricStats,
    pub gpu_stats: MetricStats,
    pub gpu_temp_stats: MetricStats,
    pub net_recv_stats: MetricStats,
    pub net_send_stats: MetricStats,
    pub disk_stats: Vec<(u32, MetricStats)>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub index: usize,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub work_x: i32,
    pub work_y: i32,
    pub work_w: i32,
    pub work_h: i32,
    pub dpi: u32,
    pub primary: bool,
}

pub fn now_unix_ms() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
