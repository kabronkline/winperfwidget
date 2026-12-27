# WinPerfWidget

An ultra-lightweight, **100% pure native Rust** Windows 11 taskbar performance widget and historical telemetry studio — inspired by the Windows 11 Weather taskbar pill and Task Manager Performance view, with deep history, rich customization, and minimal resource usage.

- **License:** [MIT License](LICENSE) (free, permissive open source)
- **Distribution:** Exclusive **Microsoft Store** release (signed by Microsoft, automatic updates, `$0` SmartScreen-free install)
- **Privacy:** [100% Local & Private — zero telemetry, zero cloud calls](PRIVACY.md)
- **Security & Provenance:** [SECURITY.md](SECURITY.md)

---

## Highlights

- **Tiny Pure Rust Footprint:** Single ~5 MB stripped LTO binary with statically linked MSVC CRT (`+crt-static`). Zero Electron, WebView2, .NET, Node, or WMI polling.
- **Taskbar Pill (Direct2D + DirectWrite):** Translucent pill in the Windows 11 Weather taskbar slot (supports Left, Center-Left, Right, or draggable Floating, multi-monitor, hover-to-open, fullscreen auto-hide, alert highlighting, and customizable `Sparkline` / `Bars` / `Ring` / `Value` metrics including `CPU W`).
- **On-Demand Rich Flyout:** Anchored Fluent flyout with quick `1m` / `5m` / `15m` / `1h` switcher, Pin toggle, `Esc` dismiss, and clickable cards that jump directly to detailed views. In **Ultra-Light** mode, closing the flyout or dashboard releases 100% of its UI memory.
- **Exact Windows 11 Theme & Accent Sync:** Automatically reads `AppsUseLightTheme`, `SystemUsesLightTheme`, `EnableTransparency`, `ColorPrevalence`, and `DWM\AccentColor` / `AccentPalette` so the Dashboard matches Windows Apps while the Taskbar Pill & Flyout match your Taskbar/Shell theme.
- **Deep Subsystem Views:**
  - **Overview:** Editable 3-column bento layout.
  - **CPU:** Task Manager-style Logical Processor grid (e.g., 6×4 for 24 cores), Overall, Core Bars, Heatmap, synchronized crosshair across all cores, Kernel/Interrupt/DPC breakdown, live **RAPL Package & Per-Core Power (W)**, **per-core actual MHz**, **parking status**, and **C1/C2/C3 residency**.
  - **Memory:** Interactive composition bar, Commit/Cached overlays, SMBIOS Type 17 DIMM details (type, speed, voltage, part number, slots).
  - **Disks:** Active %, Read/Write MB/s, IOPS, latency, queue depth, NVMe/SSD volume capacity bars.
  - **Network:** Dual Receive/Send throughput (`bps` or `B/s`), packets/s, errors, link speed, IPv4/IPv6/MAC.
  - **GPU:** 2×2 switchable engines (`3D`, `Copy`, `Video Decode`, `Video Encode`, `Compute`, `Mem Ctrl`, `Temp`, `Power`, `Fan`), VRAM, thermal/power overlay, plus live **NVML Fan RPM**, **PCIe Gen/Width**, **max boost clocks**, **slowdown/shutdown thermal limits**, and **clock throttle reasons**.
  - **Sensors & Firmware:** Built-in zero-admin silicon sensors, laptop battery status, full **UEFI / BIOS / SMBIOS / Secure Boot / POST time / TPM 2.0 / ACPI table** inventory, plus automatic read-only **HWiNFO64 & AIDA64 Shared Memory** bridge for motherboard case fans (`CPU_FAN`, `PUMP_FAN`, `SYS_FAN`), VRM/chipset temps, CPU `Tctl/Tdie`, voltages, and NVMe temps.
  - **History & Compare:** 3-tier persistent storage (`1s` raw for 1h, `10s` min/avg/max for 24h, `60s` min/avg/max for 7d), multi-metric overlay (normalized or absolute), brush drag-to-zoom, threshold spike detection with top-process attribution, and CSV/JSON export.
  - **Processes:** Live searchable & sortable top processes monitor.
  - **7-Tab Customize Studio:** 7 theme presets, 4 built-in + custom saved profiles, JSON import/export, Taskbar Pill Metric Composer, per-subsystem RGB color pickers, chart styles (`Area`, `Spline`, `Line`, `Step`, `Bars`), polling rate (`500ms`–`5s`), retention (`1–7d`), units (`°C`/`°F`, `bps`/`B/s`), alert thresholds, and About & Privacy.

---

## Measured Resource Footprint

Measured on Windows 11 26H2 (AMD Ryzen 9 9900X3D 12C/24T, 64 GB DDR5, RTX 5080):

| Metric | Value |
| --- | --- |
| Release Binary Size (`winperfwidget.exe`) | **~5.0 MB** (`+crt-static`, stripped thin-LTO) |
| Idle Daemon CPU | **~0.04%** system-wide (~1% of 1 core) |
| Idle Daemon RAM | **~49 MB** Working Set / **~31 MB** Private Bytes (~22 MB is NVIDIA `nvml.dll`) |
| Flyout Open RAM (exits cleanly on close) | **~83 MB** Working Set |
| Dashboard Open RAM (exits cleanly on close) | **~87 MB** Working Set |

---

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Space` | Pause / Resume live telemetry |
| `Ctrl + 1..9` | Jump to Overview, CPU, Memory, Disk, Network, GPU, Sensors, History, Processes |
| `Ctrl + ,` | Open Customize Studio |
| `Ctrl + E` | Export current history window as CSV |
| `F1` | Open About & Privacy |
| `Esc` (Flyout) | Dismiss unpinned flyout |
| Drag / Double-Click | Brush-zoom any chart / reset zoom |

---

## Optional: Motherboard Case Fans & Temps (HWiNFO64 / AIDA64 Bridge)

Windows 11 blocks non-admin user-mode access to Ring-0 Super I/O chips (e.g., Nuvoton NCT6687D). WinPerfWidget never installs a kernel driver; instead, it automatically reads these local shared-memory bridges in read-only mode when enabled:

- **HWiNFO64:** `Settings → Shared Memory Support → Enable`
- **AIDA64:** `Preferences → Hardware Monitoring → External Applications → Enable Shared Memory`

---

## Building From Source

Requires Windows 10/11 (x64), [Rust](https://rustup.rs/) (`stable`, `x86_64-pc-windows-msvc`), and Visual Studio C++ Build Tools + Windows 10/11 SDK. Node.js is only required to regenerate icons or build the MSIX Store package.

```powershell
# Run unit tests
cargo test

# Build optimized static-CRT release binary
cargo build --release --target x86_64-pc-windows-msvc

# Verify zero non-inbox MSVC runtime DLL imports
powershell -ExecutionPolicy Bypass -File scripts\verify-win-imports.ps1 -Path target\x86_64-pc-windows-msvc\release\winperfwidget.exe

# Package unsigned Microsoft Store MSIX + .msixupload
node scripts/build-msix.mjs --skip-build
```

See [docs/MICROSOFT_STORE_MSIX.md](docs/MICROSOFT_STORE_MSIX.md) for Microsoft Partner Center submission notes, local sideload testing, and automated CI publishing.

---

## Repository Layout

```text
├── .cargo/                 # Static CRT (+crt-static) linker config
├── .github/workflows/      # Windows CI, release cache warmer & Microsoft Store release pipeline
├── docs/                   # Microsoft Store MSIX submission & automation guide
├── icons/                  # Brand icon (.png, multi-size .ico, 32x32 RGBA)
├── msix/                   # AppxManifest.xml template
├── scripts/                # Icon generator, MSIX packager, PE import verifier & CI build script
├── src/                    # Pure native Rust daemon, Direct2D pill, telemetry, history, IPC & egui UI
├── build.rs                # Embedded Windows icon, version metadata & PerMonitorV2 manifest
├── LICENSE                 # MIT License
├── PRIVACY.md              # 100% local privacy policy
└── SECURITY.md             # Security architecture & provenance verification
```
