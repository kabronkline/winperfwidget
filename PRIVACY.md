# WinPerfWidget Privacy Policy

**Last updated:** December 27, 2026

WinPerfWidget is designed to be **100% local, private, and open source** (MIT License).

## What Data We Collect
**None.** WinPerfWidget does **not** collect, transmit, sell, or share any personal data, device identifiers, usage analytics, crash reports, or telemetry over the internet.

## Local-Only Storage
All hardware metrics, historical samples, alert spike logs, custom themes, and user preferences stay exclusively on your own Windows PC inside:

```text
%LOCALAPPDATA%\WinPerfWidget\
```

You can inspect, export (`CSV` / `JSON`), or permanently delete this data at any time from **Customize → About & Privacy → Open Local Data Folder** or **History & Compare → Clear History**.

## Network Activity
WinPerfWidget makes **zero outbound internet requests**. Inter-process communication between the taskbar widget daemon and the flyout/dashboard windows occurs exclusively over a local Windows Named Pipe (`\\.\pipe\WinPerfWidget_v1`).

## Third-Party Shared Memory Bridges
If you choose to enable Shared Memory Support in HWiNFO64 or AIDA64, WinPerfWidget opens those local memory-mapped files in **read-only mode** solely to display motherboard fan speeds, temperatures, and voltages inside the app.

## Contact
Questions or privacy inquiries: [GitHub Issues](https://github.com/kabronkline/winperfwidget/issues) or `kabronkline@gmail.com`.
