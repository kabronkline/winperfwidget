# WinPerfWidget Privacy Policy

**Last updated:** December 29, 2026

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
WinPerfWidget makes **zero outbound internet requests**. Inter-process communication between the taskbar widget daemon, the flyout/dashboard windows and the Widgets board provider occurs exclusively over a local Windows Named Pipe (`\\.\pipe\WinPerfWidget_v1`).

## Windows Widgets Board
If you pin the **Performance** widget, WinPerfWidget hands the readings that it shows (usage, clock speed, temperature, network rates, and the names of the busiest processes) to the Widgets service of Windows on the same PC, which draws the widget. This happens only while the board shows it.

## TPM and Windows Event Logs
While you have the **Sensors & Firmware** page open, WinPerfWidget reads from the event logs of Windows when the security chip (TPM) was used in the last 30 days, for what, and by which program: passkeys, sign-ins with Windows Hello, and startup checks. It does not read the accounts or websites in those logs, and it only shows the list. Nothing of it is saved or sent.

## Third-Party Shared Memory Bridges
If you choose to enable Shared Memory Support in HWiNFO64 or AIDA64, WinPerfWidget opens those local memory-mapped files in **read-only mode** solely to display motherboard fan speeds, temperatures, and voltages inside the app.

## Contact
Questions or privacy inquiries: [GitHub Issues](https://github.com/kabronkline/winperfwidget/issues) or `kabronkline@gmail.com`.
