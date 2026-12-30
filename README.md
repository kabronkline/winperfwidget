<div align="center">

<img src="icons/icon.png" alt="WinPerfWidget icon" width="96" height="96" />

# WinPerfWidget

**An ultra-lightweight, 100% pure native Rust Windows 11 taskbar performance widget and 7-day historical telemetry studio.**

Inspired by the Windows 11 Weather taskbar pill and Task Manager Performance view — built with zero Electron, zero WebView2, zero WMI polling, and zero cloud telemetry.

[![Windows CI](https://github.com/kabronkline/winperfwidget/actions/workflows/ci.yml/badge.svg)](https://github.com/kabronkline/winperfwidget/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Language: Pure Rust](https://img.shields.io/badge/Language-Pure%20Rust-orange.svg)](Cargo.toml)
[![Platform: Windows 11 / 10 x64](https://img.shields.io/badge/Platform-Windows%2011%20%7C%2010%20(x64)-0078D4.svg)](#installation)
[![Microsoft Store: Available](https://img.shields.io/badge/Microsoft%20Store-Available-00A4EF.svg)](https://apps.microsoft.com/detail/9PGWNKCT78K6)
[![Privacy: Zero Telemetry](https://img.shields.io/badge/Privacy-Zero%20Telemetry-2ea44f.svg)](PRIVACY.md)

[Screenshots](#screenshots) · [Why WinPerfWidget?](#why-winperfwidget) · [Features](#features) · [Architecture](#architecture) · [Benchmarks](#measured-resource-footprint) · [Installation](#installation) · [Build](#building-from-source) · [Privacy & Security](#privacy-security--provenance)

<br />

<img src="docs/screenshots/cpu-logical-processors.png" alt="WinPerfWidget Performance & History Studio showing a 24-core logical processor grid with live RAPL power and per-core clock speeds" width="920" />

</div>

---

## Screenshots

<p align="center">
  <img src="docs/screenshots/flyout.png" alt="WinPerfWidget on-demand dark Fluent flyout showing CPU, Memory, GPU, Storage, Network, and Top Processes" width="420" />
  <br />
  <sub><em>On-demand Fluent flyout — open it from the tray icon to glance at live sparklines, switch time windows (1m–1h), pin, or jump straight into any subsystem view.</em></sub>
</p>

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/screenshots/sensors-firmware.png" alt="Sensors and Firmware view showing per-core RAPL watts, GPU thermals/fan RPM/PCIe link, and SMBIOS/UEFI/ACPI inventory" />
      <p align="center"><sub><strong>Sensors &amp; Firmware</strong> — Zero-admin RAPL package &amp; per-core watts, live GPU thermals/fan RPM/PCIe link, UEFI Secure Boot, POST time, TPM 2.0, and ACPI tables.</sub></p>
    </td>
    <td width="50%" valign="top">
      <img src="docs/screenshots/history-compare.png" alt="History and Compare view showing multi-metric overlay chart with spike detection and CSV/JSON export" />
      <p align="center"><sub><strong>History &amp; Compare</strong> — 3-tier persistent 7-day history (1s / 10s / 60s), normalized multi-metric overlay, drag-to-zoom, spike attribution, and CSV/JSON export.</sub></p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/screenshots/customize-studio.png" alt="Customize Studio showing built-in Windows 11 theme presets, workspace profiles, and JSON backup/reset" />
      <p align="center"><sub><strong>Customize Studio</strong> — 7 theme presets, 4 built-in + custom workspace profiles, Taskbar Pill Metric Composer, per-subsystem colors, polling rate, alerts, and JSON import/export.</sub></p>
    </td>
    <td width="50%" valign="top">
      <img src="docs/screenshots/cpu-logical-processors.png" alt="CPU view displaying 24-core logical processor graphs, utilization, clock speeds, RAPL power, and cache hierarchy" />
      <p align="center"><sub><strong>CPU Logical Processors</strong> — Task Manager-inspired core grid (auto-layout, 4/6/8 columns), Overall, Core Bars, Heatmap, parking status, C1/C2/C3 residency, and synchronized crosshair.</sub></p>
    </td>
  </tr>
</table>

---

## Why WinPerfWidget?

| Capability | WinPerfWidget | Windows Task Manager | Electron / WebView2 Widgets |
| --- | :---: | :---: | :---: |
| **Idle Daemon RAM (Private Working Set)** | **~2.0 MB** *(Task Manager)* | ~60–120 MB *(window open)* | 150–400+ MB |
| **Idle Daemon Commit (Private Bytes)** | **~2.6 MB** *(zero `nvml`/`pdh`/`d2d1`)* | ~60–120 MB | 150–400+ MB |
| **Idle Daemon CPU** | **~0.01%** system-wide | ~0.5–2% *(polling open)* | ~1–4% |
| **Taskbar Pill + Quick Flyout** | Yes *(SDF + SSE2 DIB)* | No | Varies |
| **Frees 100% of UI Memory on Close** | Yes *(ephemeral UI processes)* | N/A | No |
| **Persistent 7-Day History** | Yes *(3-tier JSONL + CSV/JSON)* | No *(60s only)* | Rarely |
| **Spike Detection + Process Attribution** | Yes | No | Rarely |
| **RAPL Power, NVIDIA, SMBIOS & UEFI** | Yes *(zero-admin)* | Partial | Rarely |
| **Windows 11 Theme & Accent Sync** | Yes *(Shell + Apps independently)* | Yes | Partial |
| **Kernel Drivers Required** | **None** *(read-only bridges optional)* | None | Varies |
| **Open Source License** | **MIT** | Proprietary | Varies |

---

## Installation

### Microsoft Store (Recommended)

WinPerfWidget is distributed exclusively through the **Microsoft Store** for free, Microsoft-managed code signing (`$0`), zero SmartScreen warnings, and automatic Windows updates.

- **Store Page:** [https://apps.microsoft.com/detail/9PGWNKCT78K6](https://apps.microsoft.com/detail/9PGWNKCT78K6)
- **Store Deep Link:** `ms-windows-store://pdp/?productid=9PGWNKCT78K6`

> **Status:** live. Every new version first has to pass Microsoft's certification, so the Store can be a version behind this page for a few days. The Widgets board widget needs `v1.1.0` or newer.

### Build From Source

If you prefer to compile locally, see [Building From Source](#building-from-source) below.

---

## Features

### Windows 11 Widgets Board
- **Performance** widget next to Weather: live CPU, memory, GPU and network readings with charts of the last minute, in small, medium and large.
- Medium and large add details such as clock speed, available memory, VRAM, temperature, network peak and free disk space. The large size also shows disk activity and the busiest processes. Choose the size under **…** on the widget.
- Click a chart to open that subsystem in the full view.
- Uses your chart colors, units and alert thresholds, and follows the board's light or dark theme.
- Takes readings only while the board shows it, and works even when the taskbar monitor is not running.
- To add it, open the board (`Win + W`), choose **Add widgets**, and pin **Performance**. If it is not listed right after installing, sign out of Windows and back in once: the Windows service behind the board can miss a new app. Windows only accepts widgets from installed packages, so it comes with the Microsoft Store version.

### Taskbar Pill & On-Demand Flyout
- **Looks and acts like the Weather button:** no box of its own, a highlight under the mouse pointer, and a click opens the Widgets board (Microsoft Store version; elsewhere the flyout). The app calls the pill "readings on the taskbar" and the flyout "quick view". Windows has no way for an app to put a widget into the place of Weather itself, so the pill is a window of its own that belongs to the taskbar.
- **32-bit premultiplied BGRA DIB** taskbar pill (`UpdateLayeredWindow`) with adjustable opacity, analytical SDF anti-aliasing, branchless **128-bit SSE2 SIMD** text compositing, and zero Direct2D/DirectWrite/WARP dependencies — anchored Left (next to the Weather button), Center-Left, Right, or draggable Floating, with multi-monitor support, hover-to-open, fullscreen auto-hide, and threshold alert highlighting.
- Keeps clear of Start, the Weather button and the tray, and shows fewer readings where room is short.
- Goes and comes back together with Weather when Widgets is switched off or on in the Windows taskbar settings. **Show on Taskbar** in the tray menu shows it without Widgets too.
- Customizable metric slots (`Sparkline`, `Bars`, `Ring`, `Value`) including CPU %, CPU W, RAM, GPU %, GPU Temp, Disk, and Network.
- Anchored Fluent **Flyout** with `1m` / `5m` / `15m` / `1h` switcher, Pin toggle, `Esc` dismiss, and clickable cards that jump directly to the full view.
- Closing the Flyout or Dashboard tears down its child process completely, returning 100% of UI memory to Windows.

### Deep Subsystem Views
- **Overview** — Editable 3-column bento dashboard.
- **CPU** — Logical Processor grid (e.g., 6×4 for 24 threads), Overall, Core Bars, Heatmap, synchronized crosshair across every core, Kernel/Interrupt/DPC breakdown, live **RAPL package & per-core power (W)**, **per-core actual MHz**, **parking status**, and **C1/C2/C3 residency**.
- **Memory** — Interactive composition bar, Commit/Cached/Hardware Reserved breakdown, and SMBIOS Type 17 DIMM details (type, speed, voltage, part number, populated slots).
- **Disks** — Active %, Read/Write MB/s, IOPS, average response latency, queue depth, and automatic NVMe/SSD volume-to-drive-letter mapping.
- **Network** — Dual Receive/Send throughput (`bps` or `B/s`), packets/s, errors, link speed, and IPv4/IPv6/MAC details.
- **GPU** — Switchable 2×2 engines (`3D`, `Copy`, `Video Decode`, `Video Encode`, `Compute`, `Mem Ctrl`, `Temp`, `Power`, `Fan`), VRAM, power/thermal overlays, plus live **fan RPM**, **PCIe Gen/Width/load**, **max boost clocks**, **slowdown/shutdown thermal limits**, **P-State**, and **throttle reasons**. For each monitor: connection (such as HDMI 2.1 or DisplayPort), resolution, refresh rate, color format, and the data rate of the picture.
- **Sensors & Firmware** — Built-in zero-admin silicon sensors, laptop battery status, and full **UEFI / BIOS / SMBIOS / Secure Boot / POST time / TPM 2.0 / ACPI table** inventory. The TPM's status and its recorded uses in the last 30 days (when, what, and which program), without administrator rights.
- **History & Compare** — 3-tier persistent storage (`1s` raw for 1h, `10s` min/avg/max for 24h, `60s` min/avg/max for 7d), normalized or absolute multi-metric overlays, brush drag-to-zoom, threshold spike detection with top-process attribution, and CSV/JSON export.
- **Processes** — Live searchable and sortable top processes monitor.

### Windows 11 Theme Sync & Customize Studio
- Automatically tracks `AppsUseLightTheme`, `SystemUsesLightTheme`, `EnableTransparency`, `ColorPrevalence`, and `DWM\AccentColor` / `AccentPalette` — so the Dashboard follows Windows App mode while the Taskbar Pill and Flyout follow your Taskbar/Shell theme independently.
- **7-tab Customize Studio** with 7 built-in theme presets (`Windows 11 Light`, `Windows 11 Dark`, `Mica Midnight`, `OLED Black`, `Cyber Telemetry`, and more), 4 built-in + custom saved workspace profiles, JSON config import/export, chart styles (`Area`, `Spline`, `Line`, `Step`, `Bars`), polling interval (`500ms`–`5s`), retention (`1–7d`), units (`°C`/`°F`, `bps`/`B/s`), alert thresholds, and About & Privacy.

<details>
<summary><strong>Optional: Motherboard Case Fans &amp; Temps (HWiNFO64 / AIDA64 Read-Only Bridge)</strong></summary>

<br />

Windows 11 blocks non-admin user-mode access to Ring-0 Super I/O chips (e.g., Nuvoton NCT6687D). WinPerfWidget **never installs a kernel driver** — instead, it automatically detects and reads these local shared-memory bridges in read-only mode when enabled:

- **HWiNFO64:** `Settings → Shared Memory Support → Enable`
- **AIDA64:** `Preferences → Hardware Monitoring → External Applications → Enable Shared Memory`

This unlocks motherboard headers (`CPU_FAN`, `PUMP_FAN`, `SYS_FAN`), VRM/chipset temperatures, CPU `Tctl/Tdie`, rail voltages, and NVMe temperatures with zero added bloat.

</details>

<details>
<summary><strong>CLI Flags &amp; <code>winperfwidget://</code> Deep Links</strong></summary>

<br />

| Invocation | Behavior |
| --- | --- |
| `winperf.exe` | Starts daemon (and opens Dashboard on first launch); toggles Flyout if already running |
| `winperf.exe --background` | Starts daemon silently in the taskbar/tray (used by `StartupTask`) |
| `winperf.exe --ui flyout` | Opens the on-demand Flyout UI process |
| `winperf.exe --ui dashboard --tab <slug>` | Opens the Performance &amp; History Studio directly to a tab (`overview`, `cpu`, `memory`, `disk-0`, `net-0`, `gpu-0`, `sensors`, `history`, `processes`, `customize`) |
| `winperf.exe --diag-telemetry [file]` | Prints a live hardware inventory &amp; sample diagnostic report |
| `winperf.exe --quit` | Cleanly shuts down the running daemon |
| `winperfwidget://tab/sensors` | Protocol deep link — opens directly to the requested tab |

</details>

---

## Architecture

WinPerfWidget compiles into **three lean static-CRT Rust binaries** shipped inside the same MSIX package: an ultra-tiny **~1.22 MB resident daemon** (`winperf.exe`, **~2.0 MB** Task Manager RAM, **11 inbox DLL imports**), an ephemeral **on-demand UI binary** (`winperf-ui.exe`) spawned only while the Flyout or Studio is open, and a **~1.14 MB widget provider** (`winperf-widget.exe`) that Windows starts for the Widgets board and that ends a minute after its widget has left the screen.

```mermaid
flowchart LR
    subgraph Collectors["Zero-PDH / Zero-NVML / Zero-WMI Telemetry"]
        perflib["Perflib V2 (advapi32) & RAPL"]
        ioctl["IOCTL_DISK_PERFORMANCE"]
        d3dkmt["D3DKMT (gdi32.dll)"]
        smbios["cpuid asm / SMBIOS / UEFI / ACPI"]
        net["GetIfEntry2 & NtQuerySystemInformation"]
        shm["Read-Only HWiNFO / AIDA64"]
    end

    subgraph Daemon["winperf.exe (~2.0 MB Private WS)"]
        core["Collector Loop & Spike Detector"]
        hist["Disk-Backed 3-Tier History (1s / 10s / 60s)"]
        pipe["Named Pipe IPC (WinPerfWidget_v1)"]
        pill["SDF + SSE2 DIB Pill & System Tray"]
    end

    subgraph Ephemeral["winperf-ui.exe (freed 100% on close)"]
        flyout["Flyout (--ui flyout), Direct3D 11"]
        studio["Studio (--ui dashboard), Direct3D 11"]
    end

    subgraph Board["winperf-widget.exe (started by Windows)"]
        widget["Widgets Board Provider"]
    end

    Collectors --> core
    core --> hist
    core --> pill
    core <--> pipe
    pipe <--> flyout
    pipe <--> studio
    pipe <--> widget
    Collectors -. "without the daemon" .-> widget
```

Using inbox **Perflib V2** (`advapi32.dll`), **`IOCTL_DISK_PERFORMANCE`**, **`D3DKMT`** (`gdi32.dll`), inline x86_64 **`cpuid`**, branchless **128-bit SSE2** pill compositing, linker **`/HEAP:65536,4096` + `/STACK:131072,4096`**, and **zero `nvml.dll`/`pdh.dll`/`d2d1.dll`/`dwrite.dll`/`D3D10Warp.dll`/`dxgi.dll`/`opengl32.dll`** in the background daemon cuts Private Bytes by **91.5%** (`31.09 MB → 2.63 MB`). The Flyout and Studio draw with **Direct3D 11** instead of OpenGL. NVIDIA's `nvml.dll` takes 19 MB that a process never gets back, so a helper process asks it once for the power and temperature limits and ends after less than 0.1 s. Everything else about the graphics card comes from Windows, or on the two pages that show it from NVIDIA's small `nvapi64.dll` (~2.5 MB). The window is its own process because closing it then frees 100% of its memory; in one process with the pill, about 8 MB would stay behind.

---

## Measured Resource Footprint

Measured on **Windows 11 Home 26H2** (AMD Ryzen 9 9900X3D 12C/24T, 64 GB DDR5 6000 MT/s, NVIDIA RTX 5080). The v1.0.1 figures are with the taskbar pill visible and a full 7 days of history:

| Metric | Before Micro-Opts | v1.0.1 | Change |
| --- | ---: | ---: | ---: |
| **Daemon Task Manager "Memory" (Private WS)** | 27.96 MB | **1.99 MB** | **−92.9%** |
| **Daemon Private Bytes (Commit)** | 31.09 MB | **2.63 MB** | **−91.5%** |
| **Daemon Total Working Set** | 54.04 MB | **13.3 MB** | **−75.4%** |
| **Daemon Binary (`winperf.exe`)** | 5.29 MB | **1.22 MB** | **−76.9%** |
| **Resident Threads / OS Handles** | 13 / 331 | **6 / 180** | **−54% / −46%** |
| **Daemon PE Imports** | 22 DLLs | **11 DLLs** | **−50%** |
| **Idle Daemon CPU** *(system-wide)* | ~0.04% | **~0.01%** | **−75%** |
| **On-Demand UI (`winperf-ui.exe`, Private WS)** | ~68–76 MB *(v1.2.0)* | **~17–22 MB** *(v1.2.1)* | **−75%**, *0 MB when closed* |

---

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Space` | Pause / Resume live telemetry |
| `Ctrl + 1..9` | Jump to Overview, CPU, Memory, Disk, Network, GPU, Sensors, History, Processes |
| `Ctrl + ,` | Open Customize Studio |
| `Ctrl + E` | Export current history window as CSV |
| `F1` | Open About &amp; Privacy |
| `Esc` *(Flyout)* | Dismiss unpinned flyout |
| Drag / Double-Click | Brush-zoom any chart / reset zoom |

---

## Building From Source

### Prerequisites
- Windows 10 or Windows 11 (x64)
- [Rust](https://rustup.rs/) (`stable`, `x86_64-pc-windows-msvc`)
- Visual Studio C++ Build Tools + Windows 10/11 SDK
- Node.js *(optional — only needed to regenerate icons or package the MSIX)*

### Build, Test &amp; Verify

```powershell
# Run unit tests
cargo test

# Build optimized static-CRT release binaries (tiny daemon + widget provider + ephemeral UI)
cargo build --release --target x86_64-pc-windows-msvc --no-default-features --bin winperf --bin winperf-widget
cargo build --release --target x86_64-pc-windows-msvc --features ui --bin winperf-ui

# Verify zero non-inbox MSVC runtime DLL imports on all three binaries
powershell -ExecutionPolicy Bypass -File scripts\verify-win-imports.ps1 -Path target\x86_64-pc-windows-msvc\release\winperf.exe
powershell -ExecutionPolicy Bypass -File scripts\verify-win-imports.ps1 -Path target\x86_64-pc-windows-msvc\release\winperf-widget.exe
powershell -ExecutionPolicy Bypass -File scripts\verify-win-imports.ps1 -Path target\x86_64-pc-windows-msvc\release\winperf-ui.exe

# Package unsigned Microsoft Store MSIX + .msixupload bundle
node scripts/build-msix.mjs --skip-build

# Optional: self-signed local sideload test (dev only — never upload to Partner Center)
powershell -ExecutionPolicy Bypass -File scripts\test-msix-local.ps1
```

For Microsoft Partner Center submission notes (`runFullTrust` justification) and automated CI publishing, see [docs/MICROSOFT_STORE_MSIX.md](docs/MICROSOFT_STORE_MSIX.md).

---

## Privacy, Security &amp; Provenance

- **100% Local:** Zero outbound network calls, zero analytics, zero crash reporting, zero ads. Full policy in [PRIVACY.md](PRIVACY.md).
- **Least Privilege:** Runs strictly as `asInvoker` with no kernel drivers, no global input hooks, and `StartupTask` disabled by default (`Enabled="false"`) until explicitly opted in.
- **Supply-Chain Integrity:** GitHub Releases include full source archives, `SHA512SUMS.txt`, and **SLSA Build Provenance Attestations** generated by GitHub Actions. See [SECURITY.md](SECURITY.md) for verification instructions and vulnerability reporting.

---

## Repository Layout

```text
├── .cargo/                 # Static CRT (+crt-static) linker config
├── .github/workflows/      # Windows CI, cache warmer & automated Microsoft Store release pipeline
├── docs/                   # Microsoft Store MSIX guide & README screenshots
├── icons/                  # Brand icon (.png, multi-size .ico, tray PNG, 32x32 RGBA)
├── msix/                   # AppxManifest.xml template & widget picker screenshots
├── scripts/                # Icon generator, MSIX packager, PE import verifier & CI script
├── src/
│   ├── telemetry/          # Zero-PDH/Zero-WMI collectors (Perflib V2/RAPL, D3DKMT, IOCTL disk, cpuid/SMBIOS/UEFI, NVML)
│   ├── ui/                 # Ephemeral egui/Direct3D 11 Flyout, Studio dashboard, charts & 9 views (winperf-ui.exe)
│   ├── widget/             # Widgets board provider: engine, Adaptive Card & WinRT bindings (winperf-widget.exe)
│   └── win32/              # Daemon loop, SDF+SSE2 ARGB taskbar pill, tray & DWM helpers
├── build.rs                # Embedded Windows icon, version metadata & PerMonitorV2 manifest
├── CHANGELOG.md            # Release history
├── CONTRIBUTING.md         # Local dev workflow & contribution guidelines
├── LICENSE                 # MIT License
├── PRIVACY.md              # Zero-telemetry privacy policy
└── SECURITY.md             # Security posture & provenance verification
```

---

## Contributing &amp; Changelog

Contributions, bug reports, and feature ideas are welcome! Check [CONTRIBUTING.md](CONTRIBUTING.md) to get started, browse [CHANGELOG.md](CHANGELOG.md) for release notes, or open an issue on [GitHub Issues](https://github.com/kabronkline/winperfwidget/issues).

## License

Released under the [MIT License](LICENSE) — © 2026 Kabron Kline.
