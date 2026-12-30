use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Raised whenever saved settings have to be changed on loading; see [`AppConfig::migrated`].
const CONFIG_VERSION: u32 = 2;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Missing in files from before the first change, which then count as version 0.
    #[serde(default)]
    pub version: u32,
    pub pill: PillConfig,
    pub theme: ThemeConfig,
    pub charts: ChartsConfig,
    pub telemetry: TelemetryConfig,
    pub flyout: FlyoutConfig,
    pub dashboard: DashboardConfig,
    pub alerts: AlertsConfig,
    pub profiles: Vec<WorkspaceProfile>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            pill: PillConfig::default(),
            theme: ThemeConfig::default(),
            charts: ChartsConfig::default(),
            telemetry: TelemetryConfig::default(),
            flyout: FlyoutConfig::default(),
            dashboard: DashboardConfig::default(),
            alerts: AlertsConfig::default(),
            profiles: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PillAnchor {
    Left,
    CenterLeft,
    Right,
    Floating,
}

impl Default for PillAnchor {
    fn default() -> Self {
        Self::Left
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PillClickAction {
    /// Opens the Widgets board, as the Weather button does. Where that cannot show the widget, it
    /// opens the flyout.
    OpenWidgets,
    ToggleFlyout,
    OpenDashboard,
}

impl Default for PillClickAction {
    fn default() -> Self {
        Self::OpenWidgets
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PillMetricKind {
    Cpu,
    CpuPower,
    Gpu,
    GpuTemp,
    Memory,
    Disk,
    Network,
}

impl PillMetricKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::CpuPower => "CPU W",
            Self::Gpu => "GPU",
            Self::GpuTemp => "GPU °",
            Self::Memory => "RAM",
            Self::Disk => "Disk",
            Self::Network => "Net",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PillMetricStyle {
    Sparkline,
    Bars,
    Ring,
    Value,
}

impl Default for PillMetricStyle {
    fn default() -> Self {
        Self::Sparkline
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PillMetricConfig {
    pub kind: PillMetricKind,
    pub enabled: bool,
    pub style: PillMetricStyle,
    pub show_label: bool,
    pub custom_color: Option<String>,
}

impl Default for PillMetricConfig {
    fn default() -> Self {
        Self {
            kind: PillMetricKind::Cpu,
            enabled: true,
            style: PillMetricStyle::Sparkline,
            show_label: true,
            custom_color: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PillConfig {
    pub enabled: bool,
    pub anchor: PillAnchor,
    pub monitor_index: usize,
    pub offset_x: i32,
    pub offset_y: i32,
    pub floating_x: i32,
    pub floating_y: i32,
    pub width: i32,
    pub height: i32,
    pub corner_radius: f32,
    pub bg_opacity: f32,
    pub show_border: bool,
    pub open_on_hover: bool,
    pub hover_delay_ms: u32,
    pub click_action: PillClickAction,
    pub auto_hide_fullscreen: bool,
    /// Takes the pill off the taskbar while Widgets is turned off in the taskbar settings of Windows.
    pub follow_widgets_button: bool,
    pub metrics: Vec<PillMetricConfig>,
}

impl PillConfig {
    /// Whether the pill belongs on the screen. `widgets_button` tells whether the taskbar has the
    /// Widgets button, which has the weather on it.
    pub fn is_on(&self, widgets_button: bool) -> bool {
        self.enabled && !self.is_off_with_widgets(widgets_button)
    }

    /// Whether only the missing Widgets button keeps the pill away. A floating one is not part of
    /// the taskbar.
    pub fn is_off_with_widgets(&self, widgets_button: bool) -> bool {
        self.enabled && self.follow_widgets_button && self.anchor != PillAnchor::Floating && !widgets_button
    }

    /// Turns the pill off if it is on, or else on.
    pub fn toggle(&mut self, widgets_button: bool) {
        self.enabled = !self.is_on(widgets_button);
        // Who asks for the pill while Widgets is turned off wants to have it without Widgets.
        if self.is_off_with_widgets(widgets_button) {
            self.follow_widgets_button = false;
        }
    }
}

impl Default for PillConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            anchor: PillAnchor::Left,
            monitor_index: 0,
            offset_x: 10,
            offset_y: 0,
            floating_x: 24,
            floating_y: 24,
            width: 316,
            height: 36,
            corner_radius: 8.0,
            // Without a box of its own, as the taskbar's buttons.
            bg_opacity: 0.0,
            show_border: false,
            open_on_hover: false,
            hover_delay_ms: 300,
            click_action: PillClickAction::OpenWidgets,
            auto_hide_fullscreen: true,
            follow_widgets_button: true,
            metrics: vec![
                PillMetricConfig {
                    kind: PillMetricKind::Cpu,
                    enabled: true,
                    style: PillMetricStyle::Sparkline,
                    show_label: true,
                    custom_color: None,
                },
                PillMetricConfig {
                    kind: PillMetricKind::Gpu,
                    enabled: true,
                    style: PillMetricStyle::Value,
                    show_label: true,
                    custom_color: None,
                },
                PillMetricConfig {
                    kind: PillMetricKind::Memory,
                    enabled: true,
                    style: PillMetricStyle::Ring,
                    show_label: true,
                    custom_color: None,
                },
                PillMetricConfig {
                    kind: PillMetricKind::Network,
                    enabled: true,
                    style: PillMetricStyle::Value,
                    show_label: false,
                    custom_color: None,
                },
                PillMetricConfig {
                    kind: PillMetricKind::GpuTemp,
                    enabled: false,
                    style: PillMetricStyle::Value,
                    show_label: true,
                    custom_color: None,
                },
                PillMetricConfig {
                    kind: PillMetricKind::Disk,
                    enabled: false,
                    style: PillMetricStyle::Bars,
                    show_label: true,
                    custom_color: None,
                },
                PillMetricConfig {
                    kind: PillMetricKind::CpuPower,
                    enabled: false,
                    style: PillMetricStyle::Value,
                    show_label: true,
                    custom_color: None,
                },
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    Auto,
    Light,
    Dark,
    Custom,
}

impl Default for ThemeMode {
    fn default() -> Self {
        Self::Auto
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SurfaceStyle {
    FluentGlass,
    SolidCrisp,
    HighContrast,
}

impl Default for SurfaceStyle {
    fn default() -> Self {
        Self::FluentGlass
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FontChoice {
    SegoeUI,
    Consolas,
    Compact,
}

impl Default for FontChoice {
    fn default() -> Self {
        Self::SegoeUI
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DensityMode {
    Compact,
    Comfortable,
    Spacious,
}

impl Default for DensityMode {
    fn default() -> Self {
        Self::Comfortable
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomColors {
    pub cpu: String,
    pub cpu_kernel: String,
    pub memory: String,
    pub disk: String,
    pub net_recv: String,
    pub net_send: String,
    pub gpu: String,
    pub gpu_temp: String,
    pub vram: String,
    pub accent: String,
}

impl Default for CustomColors {
    fn default() -> Self {
        Self {
            cpu: "#117DBB".to_string(),
            cpu_kernel: "#0A4F7A".to_string(),
            memory: "#8B12AE".to_string(),
            disk: "#2E7D32".to_string(),
            net_recv: "#A61C3C".to_string(),
            net_send: "#D97706".to_string(),
            gpu: "#6B4C9A".to_string(),
            gpu_temp: "#EA580C".to_string(),
            vram: "#0D9488".to_string(),
            accent: "#0078D4".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeConfig {
    pub preset_id: String,
    pub mode: ThemeMode,
    pub colors: CustomColors,
    pub surface_style: SurfaceStyle,
    pub glass_opacity: f32,
    pub font_family: FontChoice,
    pub ui_scale: f32,
    pub density: DensityMode,
    #[serde(default = "default_true")]
    pub sync_windows_accent: bool,
    #[serde(default)]
    pub flyout_follow_apps_theme: bool,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            preset_id: "win11-light".to_string(),
            mode: ThemeMode::Auto,
            colors: CustomColors::default(),
            surface_style: SurfaceStyle::FluentGlass,
            glass_opacity: 0.94,
            font_family: FontChoice::SegoeUI,
            ui_scale: 1.0,
            density: DensityMode::Comfortable,
            sync_windows_accent: true,
            flyout_follow_apps_theme: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChartStyle {
    Area,
    Spline,
    Line,
    Step,
    Bars,
}

impl Default for ChartStyle {
    fn default() -> Self {
        Self::Area
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CpuViewMode {
    LogicalGrid,
    Overall,
    Bars,
    Heatmap,
}

impl Default for CpuViewMode {
    fn default() -> Self {
        Self::LogicalGrid
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ChartsConfig {
    pub style: ChartStyle,
    pub line_width: f32,
    pub fill_opacity: f32,
    pub show_gridlines: bool,
    pub grid_density: u32,
    pub show_axis_labels: bool,
    pub show_thresholds: bool,
    pub sync_crosshair: bool,
    pub show_stats_badges: bool,
    pub cpu_default_view: CpuViewMode,
    pub cpu_grid_cols: u32,
    pub show_kernel_times: bool,
}

impl Default for ChartsConfig {
    fn default() -> Self {
        Self {
            style: ChartStyle::Area,
            line_width: 1.4,
            fill_opacity: 0.22,
            show_gridlines: true,
            grid_density: 4,
            show_axis_labels: true,
            show_thresholds: true,
            sync_crosshair: true,
            show_stats_badges: true,
            cpu_default_view: CpuViewMode::LogicalGrid,
            cpu_grid_cols: 0, // Auto (6x4 for 24 cores)
            show_kernel_times: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TempUnit {
    Celsius,
    Fahrenheit,
}

impl Default for TempUnit {
    fn default() -> Self {
        Self::Celsius
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NetUnit {
    AutoBits,
    AutoBytes,
    Mbps,
    MBps,
}

impl Default for NetUnit {
    fn default() -> Self {
        Self::AutoBits
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResourceMode {
    UltraLight,
    InstantFlyout,
}

impl Default for ResourceMode {
    fn default() -> Self {
        Self::UltraLight
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TelemetryConfig {
    pub poll_interval_ms: u32,
    pub retention_days: u32,
    pub temp_unit: TempUnit,
    pub net_unit: NetUnit,
    pub resource_mode: ResourceMode,
    pub launch_at_startup: bool,
    #[serde(default)]
    pub always_on_nvml: bool,
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            poll_interval_ms: 1000,
            retention_days: 7,
            temp_unit: TempUnit::Celsius,
            net_unit: NetUnit::AutoBits,
            resource_mode: ResourceMode::UltraLight,
            launch_at_startup: false,
            always_on_nvml: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlyoutSize {
    Compact,
    Standard,
    Large,
}

impl Default for FlyoutSize {
    fn default() -> Self {
        Self::Standard
    }
}

impl FlyoutSize {
    pub fn dimensions(self) -> (f32, f32) {
        match self {
            Self::Compact => (420.0, 520.0),
            Self::Standard => (480.0, 620.0),
            Self::Large => (560.0, 700.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlyoutCardKind {
    Cpu,
    Memory,
    Gpu,
    Disks,
    Network,
    Processes,
}

impl FlyoutCardKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU & Cores",
            Self::Memory => "Memory",
            Self::Gpu => "GPU & Thermals",
            Self::Disks => "Storage Drives",
            Self::Network => "Network Traffic",
            Self::Processes => "Top Processes",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FlyoutCardConfig {
    pub kind: FlyoutCardKind,
    pub enabled: bool,
}

impl Default for FlyoutCardConfig {
    fn default() -> Self {
        Self {
            kind: FlyoutCardKind::Cpu,
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FlyoutConfig {
    pub size: FlyoutSize,
    pub cards: Vec<FlyoutCardConfig>,
}

impl Default for FlyoutConfig {
    fn default() -> Self {
        Self {
            size: FlyoutSize::Standard,
            cards: vec![
                FlyoutCardConfig { kind: FlyoutCardKind::Cpu, enabled: true },
                FlyoutCardConfig { kind: FlyoutCardKind::Memory, enabled: true },
                FlyoutCardConfig { kind: FlyoutCardKind::Gpu, enabled: true },
                FlyoutCardConfig { kind: FlyoutCardKind::Disks, enabled: true },
                FlyoutCardConfig { kind: FlyoutCardKind::Network, enabled: true },
                FlyoutCardConfig { kind: FlyoutCardKind::Processes, enabled: true },
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OverviewCardKind {
    CpuSummary,
    CpuCoreMatrix,
    MemoryComposition,
    GpuThermalsPower,
    StorageIo,
    NetworkTraffic,
    MultiMetricTimeline,
    TopProcesses,
    HardwareSummary,
    RecentSpikes,
}

impl OverviewCardKind {
    #[allow(dead_code)]
    pub const ALL: [OverviewCardKind; 10] = [
        Self::CpuSummary,
        Self::CpuCoreMatrix,
        Self::MemoryComposition,
        Self::GpuThermalsPower,
        Self::StorageIo,
        Self::NetworkTraffic,
        Self::MultiMetricTimeline,
        Self::TopProcesses,
        Self::HardwareSummary,
        Self::RecentSpikes,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::CpuSummary => "CPU Summary",
            Self::CpuCoreMatrix => "CPU Core Matrix",
            Self::MemoryComposition => "Memory Composition",
            Self::GpuThermalsPower => "GPU Thermals & Power",
            Self::StorageIo => "Storage I/O",
            Self::NetworkTraffic => "Network Traffic",
            Self::MultiMetricTimeline => "Multi-Metric Timeline",
            Self::TopProcesses => "Top Processes",
            Self::HardwareSummary => "Hardware Inventory",
            Self::RecentSpikes => "Recent Spikes",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OverviewCardConfig {
    pub kind: OverviewCardKind,
    pub enabled: bool,
    pub span: u8, // 1, 2, or 3 columns
}

impl Default for OverviewCardConfig {
    fn default() -> Self {
        Self {
            kind: OverviewCardKind::CpuSummary,
            enabled: true,
            span: 1,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DashboardConfig {
    pub sidebar_collapsed: bool,
    pub sidebar_order: Vec<String>,
    pub sidebar_hidden: Vec<String>,
    pub overview_cards: Vec<OverviewCardConfig>,
    pub window_width: f32,
    pub window_height: f32,
    /// Whether the tip about the Widgets board has been closed.
    pub widget_tip_closed: bool,
}

impl Default for DashboardConfig {
    fn default() -> Self {
        Self {
            sidebar_collapsed: false,
            sidebar_order: vec![
                "overview".into(),
                "cpu".into(),
                "memory".into(),
                "disks".into(),
                "network".into(),
                "gpus".into(),
                "sensors".into(),
                "history".into(),
                "processes".into(),
                "customize".into(),
            ],
            sidebar_hidden: Vec::new(),
            overview_cards: vec![
                OverviewCardConfig { kind: OverviewCardKind::CpuSummary, enabled: true, span: 1 },
                OverviewCardConfig { kind: OverviewCardKind::MemoryComposition, enabled: true, span: 1 },
                OverviewCardConfig { kind: OverviewCardKind::GpuThermalsPower, enabled: true, span: 1 },
                OverviewCardConfig { kind: OverviewCardKind::CpuCoreMatrix, enabled: true, span: 2 },
                OverviewCardConfig { kind: OverviewCardKind::NetworkTraffic, enabled: true, span: 1 },
                OverviewCardConfig { kind: OverviewCardKind::StorageIo, enabled: true, span: 1 },
                OverviewCardConfig { kind: OverviewCardKind::MultiMetricTimeline, enabled: true, span: 2 },
                OverviewCardConfig { kind: OverviewCardKind::TopProcesses, enabled: true, span: 2 },
                OverviewCardConfig { kind: OverviewCardKind::RecentSpikes, enabled: true, span: 1 },
                OverviewCardConfig { kind: OverviewCardKind::HardwareSummary, enabled: false, span: 3 },
            ],
            window_width: 1320.0,
            window_height: 860.0,
            widget_tip_closed: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AlertRule {
    pub enabled: bool,
    pub warning: f32,
    pub critical: f32,
}

impl Default for AlertRule {
    fn default() -> Self {
        Self {
            enabled: true,
            warning: 85.0,
            critical: 95.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AlertsConfig {
    pub pill_flash_on_alert: bool,
    pub show_spike_markers: bool,
    pub cpu_pct: AlertRule,
    pub mem_pct: AlertRule,
    pub gpu_pct: AlertRule,
    pub gpu_temp_c: AlertRule,
    pub disk_pct: AlertRule,
}

impl Default for AlertsConfig {
    fn default() -> Self {
        Self {
            pill_flash_on_alert: true,
            show_spike_markers: true,
            cpu_pct: AlertRule { enabled: true, warning: 85.0, critical: 95.0 },
            mem_pct: AlertRule { enabled: true, warning: 85.0, critical: 95.0 },
            gpu_pct: AlertRule { enabled: false, warning: 95.0, critical: 99.0 },
            gpu_temp_c: AlertRule { enabled: true, warning: 78.0, critical: 88.0 },
            disk_pct: AlertRule { enabled: true, warning: 90.0, critical: 98.0 },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThemePreset {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub is_dark: bool,
    pub bg_app: &'static str,
    pub bg_surface: &'static str,
    pub bg_elevated: &'static str,
    pub border: &'static str,
    pub text_primary: &'static str,
    pub text_secondary: &'static str,
    pub cpu: &'static str,
    pub cpu_kernel: &'static str,
    pub memory: &'static str,
    pub disk: &'static str,
    pub net_recv: &'static str,
    pub net_send: &'static str,
    pub gpu: &'static str,
    pub gpu_temp: &'static str,
    pub vram: &'static str,
    pub accent: &'static str,
}

pub const THEME_PRESETS: &[ThemePreset] = &[
    ThemePreset {
        id: "win11-light",
        name: "Windows 11 Light",
        description: "Crisp Task Manager Fluent light palette",
        is_dark: false,
        bg_app: "#F3F3F3",
        bg_surface: "#FFFFFF",
        bg_elevated: "#FAFAFA",
        border: "#D8D8D8",
        text_primary: "#1A1A1A",
        text_secondary: "#5F6368",
        cpu: "#117DBB",
        cpu_kernel: "#09507A",
        memory: "#8B12AE",
        disk: "#2E7D32",
        net_recv: "#A61C3C",
        net_send: "#D97706",
        gpu: "#6B4C9A",
        gpu_temp: "#EA580C",
        vram: "#0D9488",
        accent: "#0078D4",
    },
    ThemePreset {
        id: "win11-dark",
        name: "Windows 11 Dark",
        description: "Fluent Mica dark surface with crisp hues",
        is_dark: true,
        bg_app: "#1C1C1C",
        bg_surface: "#262626",
        bg_elevated: "#303030",
        border: "#3D3D3D",
        text_primary: "#F3F4F6",
        text_secondary: "#A1A1AA",
        cpu: "#38BDF8",
        cpu_kernel: "#0284C7",
        memory: "#C084FC",
        disk: "#4ADE80",
        net_recv: "#FB7185",
        net_send: "#FBBF24",
        gpu: "#A78BFA",
        gpu_temp: "#FB923C",
        vram: "#2DD4BF",
        accent: "#60A5FA",
    },
    ThemePreset {
        id: "mica-midnight",
        name: "Mica Midnight",
        description: "Deep navy-slate glassmorphic palette",
        is_dark: true,
        bg_app: "#0F172A",
        bg_surface: "#1E293B",
        bg_elevated: "#273549",
        border: "#334155",
        text_primary: "#F1F5F9",
        text_secondary: "#94A3B8",
        cpu: "#38BDF8",
        cpu_kernel: "#0369A1",
        memory: "#A78BFA",
        disk: "#34D399",
        net_recv: "#F472B6",
        net_send: "#FCD34D",
        gpu: "#818CF8",
        gpu_temp: "#FB923C",
        vram: "#2DD4BF",
        accent: "#38BDF8",
    },
    ThemePreset {
        id: "oled-black",
        name: "OLED Black",
        description: "Pure black contrast with razor hairlines",
        is_dark: true,
        bg_app: "#000000",
        bg_surface: "#0B0B0D",
        bg_elevated: "#151519",
        border: "#27272E",
        text_primary: "#FFFFFF",
        text_secondary: "#8E8E93",
        cpu: "#00D4FF",
        cpu_kernel: "#0077AA",
        memory: "#D946EF",
        disk: "#22C55E",
        net_recv: "#FF4D6D",
        net_send: "#F59E0B",
        gpu: "#8B5CF6",
        gpu_temp: "#FF7849",
        vram: "#14B8A6",
        accent: "#00D4FF",
    },
    ThemePreset {
        id: "cyber-telemetry",
        name: "Cyber Telemetry",
        description: "High-contrast cyan, magenta & lime HUD",
        is_dark: true,
        bg_app: "#0B0E14",
        bg_surface: "#121722",
        bg_elevated: "#1A2233",
        border: "#2A3650",
        text_primary: "#E6F1FF",
        text_secondary: "#7F93B3",
        cpu: "#00F0FF",
        cpu_kernel: "#0088AA",
        memory: "#FF2A85",
        disk: "#A3FF12",
        net_recv: "#FF5E7E",
        net_send: "#FFD166",
        gpu: "#B565FF",
        gpu_temp: "#FF8C42",
        vram: "#00E5A3",
        accent: "#00F0FF",
    },
    ThemePreset {
        id: "nordic-slate",
        name: "Nordic Slate",
        description: "Calm Nord frost and aurora accents",
        is_dark: true,
        bg_app: "#242933",
        bg_surface: "#2E3440",
        bg_elevated: "#3B4252",
        border: "#4C566A",
        text_primary: "#ECEFF4",
        text_secondary: "#D8DEE9",
        cpu: "#88C0D0",
        cpu_kernel: "#5E81AC",
        memory: "#B48EAD",
        disk: "#A3BE8C",
        net_recv: "#BF616A",
        net_send: "#EBCB8B",
        gpu: "#81A1C1",
        gpu_temp: "#D08770",
        vram: "#8FBCBB",
        accent: "#88C0D0",
    },
    ThemePreset {
        id: "retro-terminal",
        name: "Retro Terminal",
        description: "Warm phosphor amber & green CRT styling",
        is_dark: true,
        bg_app: "#12110E",
        bg_surface: "#1A1813",
        bg_elevated: "#24211A",
        border: "#3D3628",
        text_primary: "#F5DEB3",
        text_secondary: "#A69879",
        cpu: "#FFB000",
        cpu_kernel: "#B37400",
        memory: "#E6A23C",
        disk: "#6BCB77",
        net_recv: "#FF6B6B",
        net_send: "#FFD93D",
        gpu: "#F4A261",
        gpu_temp: "#E76F51",
        vram: "#76C893",
        accent: "#FFB000",
    },
];

pub fn find_preset(id: &str) -> &'static ThemePreset {
    THEME_PRESETS
        .iter()
        .find(|p| p.id == id)
        .unwrap_or(&THEME_PRESETS[0])
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceProfile {
    pub id: String,
    pub name: String,
    pub builtin: bool,
    pub snapshot: Box<AppConfigSnapshot>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfigSnapshot {
    pub pill: PillConfig,
    pub theme: ThemeConfig,
    pub charts: ChartsConfig,
    pub flyout: FlyoutConfig,
}

impl AppConfig {
    pub fn apply_preset(&mut self, preset_id: &str) {
        let p = find_preset(preset_id);
        self.theme.preset_id = p.id.to_string();
        self.theme.mode = if p.is_dark { ThemeMode::Dark } else { ThemeMode::Light };
        self.theme.colors = CustomColors {
            cpu: p.cpu.to_string(),
            cpu_kernel: p.cpu_kernel.to_string(),
            memory: p.memory.to_string(),
            disk: p.disk.to_string(),
            net_recv: p.net_recv.to_string(),
            net_send: p.net_send.to_string(),
            gpu: p.gpu.to_string(),
            gpu_temp: p.gpu_temp.to_string(),
            vram: p.vram.to_string(),
            accent: p.accent.to_string(),
        };
    }

    pub fn apply_builtin_workspace(&mut self, id: &str) {
        match id {
            "task-manager-plus" => {
                self.pill = PillConfig::default();
                self.charts = ChartsConfig::default();
                self.flyout = FlyoutConfig::default();
                self.theme.density = DensityMode::Comfortable;
                self.apply_preset("win11-light");
                self.theme.mode = ThemeMode::Auto;
            }
            "gaming-hud" => {
                self.apply_preset("cyber-telemetry");
                self.pill.width = 330;
                self.pill.height = 38;
                self.pill.auto_hide_fullscreen = true;
                self.pill.metrics = vec![
                    PillMetricConfig { kind: PillMetricKind::Gpu, enabled: true, style: PillMetricStyle::Bars, show_label: true, custom_color: None },
                    PillMetricConfig { kind: PillMetricKind::GpuTemp, enabled: true, style: PillMetricStyle::Value, show_label: true, custom_color: None },
                    PillMetricConfig { kind: PillMetricKind::Cpu, enabled: true, style: PillMetricStyle::Sparkline, show_label: true, custom_color: None },
                    PillMetricConfig { kind: PillMetricKind::Memory, enabled: true, style: PillMetricStyle::Value, show_label: true, custom_color: None },
                    PillMetricConfig { kind: PillMetricKind::Network, enabled: false, style: PillMetricStyle::Value, show_label: false, custom_color: None },
                    PillMetricConfig { kind: PillMetricKind::Disk, enabled: false, style: PillMetricStyle::Bars, show_label: true, custom_color: None },
                ];
                self.charts.style = ChartStyle::Area;
                self.charts.show_thresholds = true;
                self.charts.cpu_default_view = CpuViewMode::Heatmap;
            }
            "dev-server" => {
                self.apply_preset("mica-midnight");
                self.charts.style = ChartStyle::Line;
                self.charts.show_kernel_times = true;
                self.charts.show_stats_badges = true;
                self.charts.cpu_default_view = CpuViewMode::Overall;
                self.theme.font_family = FontChoice::Consolas;
                self.theme.density = DensityMode::Compact;
                self.pill.width = 350;
                self.pill.metrics = vec![
                    PillMetricConfig { kind: PillMetricKind::Cpu, enabled: true, style: PillMetricStyle::Sparkline, show_label: true, custom_color: None },
                    PillMetricConfig { kind: PillMetricKind::Memory, enabled: true, style: PillMetricStyle::Value, show_label: true, custom_color: None },
                    PillMetricConfig { kind: PillMetricKind::Disk, enabled: true, style: PillMetricStyle::Bars, show_label: true, custom_color: None },
                    PillMetricConfig { kind: PillMetricKind::Network, enabled: true, style: PillMetricStyle::Value, show_label: true, custom_color: None },
                    PillMetricConfig { kind: PillMetricKind::Gpu, enabled: false, style: PillMetricStyle::Value, show_label: true, custom_color: None },
                    PillMetricConfig { kind: PillMetricKind::GpuTemp, enabled: false, style: PillMetricStyle::Value, show_label: true, custom_color: None },
                ];
            }
            "minimal-pill" => {
                self.pill.width = 185;
                self.pill.height = 34;
                self.pill.corner_radius = 17.0;
                self.pill.metrics = vec![
                    PillMetricConfig { kind: PillMetricKind::Cpu, enabled: true, style: PillMetricStyle::Value, show_label: true, custom_color: None },
                    PillMetricConfig { kind: PillMetricKind::Memory, enabled: true, style: PillMetricStyle::Ring, show_label: true, custom_color: None },
                    PillMetricConfig { kind: PillMetricKind::Gpu, enabled: false, style: PillMetricStyle::Value, show_label: true, custom_color: None },
                    PillMetricConfig { kind: PillMetricKind::GpuTemp, enabled: false, style: PillMetricStyle::Value, show_label: true, custom_color: None },
                    PillMetricConfig { kind: PillMetricKind::Network, enabled: false, style: PillMetricStyle::Value, show_label: false, custom_color: None },
                    PillMetricConfig { kind: PillMetricKind::Disk, enabled: false, style: PillMetricStyle::Bars, show_label: true, custom_color: None },
                ];
            }
            _ => {
                if let Some(p) = self.profiles.iter().find(|p| p.id == id).cloned() {
                    self.pill = p.snapshot.pill;
                    self.theme = p.snapshot.theme;
                    self.charts = p.snapshot.charts;
                    self.flyout = p.snapshot.flyout;
                }
            }
        }
    }

    pub fn save_custom_profile(&mut self, name: String) -> String {
        let trimmed = name.trim().to_string();
        let label = if trimmed.is_empty() {
            format!("Profile {}", self.profiles.len() + 1)
        } else {
            trimmed
        };
        let id = format!("user-{}", crate::model::now_unix_ms());
        self.profiles.push(WorkspaceProfile {
            id: id.clone(),
            name: label,
            builtin: false,
            snapshot: Box::new(AppConfigSnapshot {
                pill: self.pill.clone(),
                theme: self.theme.clone(),
                charts: self.charts.clone(),
                flyout: self.flyout.clone(),
            }),
        });
        id
    }

    pub fn delete_profile(&mut self, id: &str) {
        self.profiles.retain(|p| p.id != id || p.builtin);
    }

    pub fn export_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| e.to_string())
    }

    pub fn import_json(json: &str) -> Result<Self, String> {
        serde_json::from_str::<Self>(json).map(Self::migrated).map_err(|e| e.to_string())
    }

    /// Brings settings that an older version has saved up to date.
    fn migrated(mut self) -> Self {
        // Every value is saved, so an old default has to be told from a choice by its value.
        let pills = self.profiles.iter_mut().map(|p| &mut p.snapshot.pill);
        for pill in pills.chain([&mut self.pill]) {
            if self.version < 1 && pill.bg_opacity == 0.78 {
                pill.bg_opacity = 1.0;
            }
            if self.version < 2 {
                let new = PillConfig::default();
                if pill.bg_opacity == 1.0 && pill.show_border {
                    (pill.bg_opacity, pill.show_border) = (new.bg_opacity, new.show_border);
                }
                if pill.click_action == PillClickAction::ToggleFlyout {
                    pill.click_action = new.click_action;
                }
            }
        }
        self.version = CONFIG_VERSION;
        self
    }
}

pub fn app_data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("WinPerfWidget")
}

/// The widget's program leaves this file once the widget is on the Widgets board.
pub fn widget_added_path(dir: &Path) -> PathBuf {
    dir.join("widget-added")
}

pub fn config_path(dir: &Path) -> PathBuf {
    dir.join("config.json")
}

pub fn load_config_from(dir: &Path) -> AppConfig {
    let path = config_path(dir);
    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(cfg) = AppConfig::import_json(&raw) {
            return cfg;
        }
    }
    AppConfig::default()
}

pub fn save_config_to(dir: &Path, cfg: &AppConfig) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let json = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    let path = config_path(dir);
    let tmp = dir.join("config.json.tmp");
    fs::write(&tmp, json).map_err(|e| e.to_string())?;
    let _ = fs::rename(&tmp, &path).or_else(|_| fs::copy(&tmp, &path).map(|_| ()));
    let _ = fs::remove_file(&tmp);
    Ok(())
}

pub fn parse_hex_rgb(hex: &str) -> (u8, u8, u8) {
    let s = hex.trim().trim_start_matches('#');
    if s.len() >= 6 {
        let r = u8::from_str_radix(&s[0..2], 16).unwrap_or(0);
        let g = u8::from_str_radix(&s[2..4], 16).unwrap_or(120);
        let b = u8::from_str_radix(&s[4..6], 16).unwrap_or(212);
        (r, g, b)
    } else {
        (0, 120, 212)
    }
}

pub fn rgb_to_hex(r: u8, g: u8, b: u8) -> String {
    format!("#{:02X}{:02X}{:02X}", r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_partial_json_migration() {
        let partial = r#"{"pill": {"width": 400}, "theme": {"preset_id": "win11-dark"}}"#;
        let cfg = AppConfig::import_json(partial).expect("should parse partial json");
        assert_eq!(cfg.pill.width, 400);
        assert_eq!(cfg.pill.height, 36);
        assert_eq!(cfg.theme.preset_id, "win11-dark");
        assert_eq!(cfg.telemetry.poll_interval_ms, 1000);
        assert!(!cfg.pill.metrics.is_empty());
    }

    #[test]
    fn test_old_default_look_is_replaced_once() {
        let load = |json: &str| AppConfig::import_json(json).unwrap();
        let look = |json: &str| {
            let pill = load(json).pill;
            (pill.bg_opacity, pill.show_border)
        };
        // Written by 1.0.1 and by 1.2.2 without anyone touching the slider, and with chosen values.
        assert_eq!(look(r#"{"pill": {"bg_opacity": 0.78, "show_border": true}}"#), (0.0, false));
        assert_eq!(look(r#"{"version": 1, "pill": {"bg_opacity": 1.0, "show_border": true}}"#), (0.0, false));
        assert_eq!(look(r#"{"pill": {"bg_opacity": 0.6, "show_border": true}}"#), (0.6, true));
        assert_eq!(look(r#"{"version": 1, "pill": {"bg_opacity": 1.0, "show_border": false}}"#), (1.0, false));

        let mut old = AppConfig { version: 0, ..Default::default() };
        (old.pill.bg_opacity, old.pill.show_border) = (0.78, true);
        old.save_custom_profile("Mine".into());
        old.pill.bg_opacity = 0.5;
        let loaded = load(&old.export_json().unwrap());
        assert_eq!(loaded.pill.bg_opacity, 0.5);
        assert_eq!(loaded.profiles[0].snapshot.pill.bg_opacity, 0.0);

        // From then on the old defaults are choices like any other.
        let mut chosen = loaded;
        for opacity in [0.78, 1.0] {
            (chosen.pill.bg_opacity, chosen.pill.show_border) = (opacity, true);
            assert_eq!(look(&chosen.export_json().unwrap()), (opacity, true));
        }
    }

    #[test]
    fn test_old_default_click_is_replaced_once() {
        let click = |json: &str| AppConfig::import_json(json).unwrap().pill.click_action;
        let old = |action| format!(r#"{{"version": 1, "pill": {{"click_action": "{action}"}}}}"#);
        assert_eq!(click(&old("ToggleFlyout")), PillClickAction::OpenWidgets);
        assert_eq!(click(&old("OpenDashboard")), PillClickAction::OpenDashboard);

        let mut chosen = AppConfig::default();
        chosen.pill.click_action = PillClickAction::ToggleFlyout;
        assert_eq!(click(&chosen.export_json().unwrap()), PillClickAction::ToggleFlyout);
    }

    #[test]
    fn test_pill_follows_the_widgets_button() {
        // Saved by a version that did not have the setting yet.
        let mut pill = AppConfig::import_json(r#"{"version": 2, "pill": {"width": 316}}"#).unwrap().pill;
        assert!(pill.is_on(true) && !pill.is_on(false));
        assert!(!pill.is_off_with_widgets(true) && pill.is_off_with_widgets(false));

        let floating = PillConfig { anchor: PillAnchor::Floating, ..pill.clone() };
        assert!(floating.is_on(false), "a floating pill is not part of the taskbar");

        // Turned off and on again while there is a Widgets button, the pill keeps following it.
        pill.toggle(true);
        assert!(!pill.is_on(true) && !pill.is_off_with_widgets(false));
        pill.toggle(true);
        assert!(pill.is_on(true) && !pill.is_on(false));

        // Asked for without one, it stays.
        pill.toggle(false);
        assert!(pill.is_on(true) && pill.is_on(false));
        pill.toggle(false);
        assert!(!pill.is_on(true) && !pill.is_on(false));
    }

    #[test]
    fn test_preset_and_profile_roundtrip() {
        let mut cfg = AppConfig::default();
        cfg.apply_preset("cyber-telemetry");
        assert_eq!(cfg.theme.mode, ThemeMode::Dark);
        assert_eq!(cfg.theme.colors.cpu, "#00F0FF");

        let id = cfg.save_custom_profile("My Custom".into());
        cfg.apply_preset("win11-light");
        assert_eq!(cfg.theme.colors.cpu, "#117DBB");

        cfg.apply_builtin_workspace(&id);
        assert_eq!(cfg.theme.colors.cpu, "#00F0FF");

        cfg.delete_profile(&id);
        assert!(cfg.profiles.is_empty());

        let exported = cfg.export_json().unwrap();
        let imported = AppConfig::import_json(&exported).unwrap();
        assert_eq!(imported.theme.colors.cpu, "#00F0FF");
    }

    #[test]
    fn test_save_and_load_disk() {
        let dir = std::env::temp_dir().join(format!("wpw_cfg_test_{}", crate::model::now_unix_ms()));
        let mut cfg = AppConfig::default();
        cfg.telemetry.poll_interval_ms = 500;
        cfg.pill.open_on_hover = true;
        save_config_to(&dir, &cfg).unwrap();
        let loaded = load_config_from(&dir);
        assert_eq!(loaded.telemetry.poll_interval_ms, 500);
        assert!(loaded.pill.open_on_hover);
        let _ = fs::remove_dir_all(&dir);
    }
}
