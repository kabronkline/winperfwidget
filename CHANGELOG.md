# Changelog

All notable changes to **WinPerfWidget** are documented here.

## [1.3.1] — 2026-12-30
### Changed
- **Turning off Widgets in Windows also hides the taskbar readings.** With the Widgets switch under Settings → Personalization → Taskbar they go and come back at the same moment as Weather. Before, they stayed and moved into its place. To have them without Widgets, choose **Show on Taskbar** in the menu of the tray icon, or clear the new option under Customize → Taskbar. Floating readings always stay.

## [1.3.0] — 2026-12-30
### Changed
- **A click on the taskbar readings opens the Widgets board**, the panel that the Weather button opens. A second click closes it. Before, it opened a window of the app. That window, now called quick view, stays in the right-click menu and on the tray icon, and Customize → Taskbar sets what a click opens.
- **Taskbar readings look like the Weather button:** no box around them, and a light highlight under the mouse pointer. Settings with the old default look and click change over once; a chosen opacity or click action stays.
- **The program is now `winperf.exe`**, because the widget is only one part of it. The window is `winperf-ui.exe` and the widget `winperf-widget.exe`. Settings, history, `winperfwidget://` links and the Store page stay as they are.
- **More in the widget:** every chart has a second reading, such as processes, available memory, VRAM or the network peak, and the free space of your drives is there too. The large size shows used space as bars, disk reads and writes, and one more process. To change the size, choose **…** on the widget.
- **Clearer names:** "taskbar pill" is now "readings on the taskbar", and "flyout" is "quick view".

### Fixed
- **Taskbar readings gone for a moment:** they stay visible when the Widgets board opens or closes and when the taskbar is clicked. Before, the taskbar could cover them for up to three seconds.

## [1.2.2] — 2026-12-29
### Fixed
- **Busy cursor over the taskbar pill:** the mouse pointer stays an arrow. Before, it turned into the spinning circle for as long as it was over the pill.

## [1.2.1] — 2026-12-29
### Changed
- **Dashboard and flyout use a quarter of the memory:** about 17 to 22 MB instead of 68 to 76 MB (Task Manager's "Memory" column, with an NVIDIA RTX 5080). They draw with Direct3D 11 instead of OpenGL, and no longer load NVIDIA's large library NVML, which also held up the window for about 60 ms with every reading.
- **Graphics card values from other sources:** clocks, power and the PCIe link come from Windows, so they no longer need an NVIDIA card. Without one, the power is a percentage. The GPU page shows the load of the PCIe link in percent instead of KB/s, and the throttle reasons have new names.

### Fixed
- **Graphics memory too low in the history:** it now records the same value as Task Manager. Before, more than 1 GB could be missing. The history up to now keeps its old values.
- **Opening a dashboard that is already open:** "Open Full Dashboard" in the menu, a middle click on the pill and "Full View" in the flyout bring it to the front, also when it is minimized, and it stays on its page. Before, nothing happened.
- **Overview page wider than the window:** each card shows its lines one below the other instead of side by side, so all cards fit, from the smallest window to a wide one. With a large interface scale in a small window there are two columns instead of three. Long process names are cut and no longer lie over the numbers.
- **Empty boxes instead of symbols:** the sidebar button and the entries Overview, Sensors & Firmware, and History & Compare show their symbols.

## [1.2.0] — 2026-12-29
### Added
- **Help with adding the widget:** the Microsoft Store version says once in the dashboard how to add the widget to the Widgets board, with a button that opens the board. The tip goes away by itself when the widget is there. The steps stay under Customize → About & Privacy.
- **Monitor connections on the GPU page:** for each monitor the kind of connection (such as HDMI 2.1 or DisplayPort), resolution, refresh rate, color format, the data rate of the picture, and what an HDMI monitor accepts at most. With an NVIDIA card, DisplayPort links also show their version, lanes and speed.
- **TPM on the Sensors & Firmware page:** version, maker, firmware, status, failed tries and stored keys of the security chip, and a list of its recorded uses in the last 30 days with the time and the program, such as passkey sign-ins. It needs no administrator rights and causes no prompts. Windows does not tell how busy the chip is.

### Changed
- **Shorter name:** Windows and the app now say "Performance": the Start menu, the Widgets board, the window titles, the tray icon and Task Manager. The project and its Microsoft Store page are still called WinPerfWidget, and settings and history stay where they are.

### Known Issues
- **Widget not offered right after installing:** the Windows service behind the Widgets board can miss an app that is installed while it runs. Signing out of Windows and back in once makes it appear.

## [1.1.0] — 2026-12-29
### Added
- **Widget for the Windows 11 Widgets board:** "System performance" shows live CPU, memory, GPU and network readings with charts of the last minute, in three sizes. The large size also lists the busiest processes, and a click on a chart opens its full view. The widget comes with the Microsoft Store version and takes readings only while the board shows it.

### Fixed
- **Taskbar pill over the Weather button:** the pill now sits next to it, and also keeps clear of Start and the tray. Where room is short it shows fewer readings. If the Weather button is turned off, the pill still uses that corner.
- **Taskbar pill hard to read:** the background is solid by default instead of 22% see-through, the text is drawn more finely, labels are larger, and the upload speed is no longer cut off. The opacity can still be changed; a value you have set yourself is kept.
- **Tray icon after an Explorer restart:** the icon comes back when Explorer crashes or restarts. It also appears when the app was started before the taskbar was there.
- **Windows left open after quitting:** the dashboard and the flyout close when the background process ends. Before, they stayed open without live data.
- **Links to the dashboard:** a `winperfwidget://` link brings the dashboard to the front. Before, it could open behind other windows, and an open one only changed its tab.

## [1.0.1] — 2026-12-27
### Fixed
- **Taskbar pill missing at launch:** the pill now appears as soon as the app starts. Before, it stayed hidden until it was switched off and on again.
- **Crash while the right-click menu was open:** leaving the pill or tray menu open for about two seconds ended the app.
- **GPU usage with no window open:** shows the busiest engine instead of the sum of all engines.
- **"Pause Telemetry" in the tray menu** now stops collecting instead of only showing a check mark.
- **Spike attribution:** a program that started moments before a spike can now be named as its cause.

### Changed
- **Background process:** 86% less CPU, 84% fewer wakeups, and 53% less RAM (4.3 MB → 2.0 MB) with the pill visible and a full 7 days of history. Peak memory at startup drops from 33 MB to under 3 MB.
- **Dashboard and flyout:** repaint when new data arrives instead of four times a second, and 24-hour and 7-day charts load in well under a second. Charts merge long ranges into at most 1,200 points; exports still keep every row.
- **History files:** rows are appended and files are rotated by rename instead of being rewritten every 5 minutes. Up to two full windows (`*.prev.jsonl`) can be on disk.
- **With no window open:** processes are only listed when a spike has to be explained, and GPU engines other than 3D and the busiest one refresh every few seconds.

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
