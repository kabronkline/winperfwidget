# Changelog

All notable changes to **WinPerfWidget** are documented here.

## [1.0.0] — 2026-12-27
### Added
- **Pure Native Rust Architecture:** Single ~5 MB stripped LTO binary (`+crt-static`, zero runtime dependencies, zero Electron/WebView2/.NET/WMI polling).
- **Windows 11 Taskbar Pill & System Tray:** Translucent software Direct2D + DirectWrite pill with customizable anchor slots (Left, Center-Left, Right, Floating drag-anywhere), multi-monitor support, hover-to-open, fullscreen auto-hide, alert highlighting, and configurable metric styles (`Sparkline`, `Bars`, `Ring`, `Value`, including `CPU W`).
- **On-Demand Rich Flyout:** Anchored Fluent flyout with quick `1m`/`5m`/`15m`/`1h` switcher, pin toggle, `Esc` dismissal, clickable cards, and Ultra-Light memory release on close.
- **Full Performance & History Studio:**
  - **Overview:** Editable 3-column bento dashboard.
  - **CPU:** Task Manager-inspired Logical Processor grid (6×4 for 24 cores), Overall, Core Bars, Heatmap, synchronized crosshair across all cores, kernel/interrupt/DPC metrics, live RAPL package & per-core Watts, per-core actual MHz, parking status, and C1/C2/C3 residency.
  - **Memory:** Interactive composition bar, Commit/Cached overlays, SMBIOS Type 17 DDR5 specs (speed, voltage, part number, slots).
  - **Disks:** Active %, Read/Write MB/s, IOPS, latency, queue depth, NVMe/SSD volume bars, and elevated NVMe temp support.
  - **Network:** Dual Recv/Send throughput (`bps` or `B/s`), packets/s, errors, link speed, IPv4/IPv6/MAC.
  - **GPU:** 2×2 switchable engines (`3D`, `Copy`, `Video Decode`, `Video Encode`, `Compute`, `Mem Ctrl`, `Temp`, `Power`, `Fan`), VRAM, thermal/power overlay, NVML Fan RPM, PCIe Gen/Width, max boost clocks, slowdown/shutdown limits, and clock reason flags.
  - **Sensors & Firmware:** Built-in RAPL & NVML silicon telemetry, battery status (laptops), full SMBIOS/UEFI/Secure Boot/POST time/TPM/ACPI firmware inventory, and read-only HWiNFO64 / AIDA64 shared-memory sensor bridge.
  - **History & Compare:** 3-tier persistent storage (`1s` raw / `10s` / `60s`, up to 7 days), normalized or absolute multi-metric overlay, drag-to-zoom, spike detection with process attribution, and CSV/JSON export.
  - **Processes:** Live searchable and sortable top processes monitor.
  - **7-Tab Customize Studio:** Profiles & Presets, Taskbar Pill, Theme & Colors (with exact Windows 11 mixed Light/Dark + Accent color sync), Charts & Telemetry, Layout & Flyout, Alerts & Thresholds, and About & Privacy with keyboard shortcuts.
- **Microsoft Store Exclusive MSIX Packaging & CI/CD:** `AppxManifest.xml` with `winperfwidget://` protocol and `--background` `StartupTask`, automated Windows CI, cache warming, static-CRT PE import verification, `.msixupload` generation, SLSA provenance, and automated Partner Center publishing via `msstore` CLI.
