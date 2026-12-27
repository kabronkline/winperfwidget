# Security Policy

## Architecture & Minimal Privilege
- **Pure Native Rust + Static CRT:** Compiled as a single self-contained `x86_64-pc-windows-msvc` executable with `+crt-static` (verified in CI by `scripts/verify-win-imports.ps1` to ensure zero non-inbox MSVC runtime DLL imports).
- **No Kernel Drivers:** WinPerfWidget never installs or loads any kernel driver (no `WinRing0`, no unsigned drivers). It runs strictly in user mode (`asInvoker`).
- **Zero Outbound Network Calls:** All telemetry stays locally on your machine. IPC uses a local Windows Named Pipe (`\\.\pipe\WinPerfWidget_v1`).
- **Read-Only Hardware Interfaces:** Hardware inventory and live sensors use documented Windows APIs (`PDH`, `GetLogicalProcessorInformationEx`, `GetSystemFirmwareTable`, `GetIfTable2`, `GlobalMemoryStatusEx`, `GetPerformanceInfo`, `GetSystemPowerStatus`, `nvml.dll`). Optional HWiNFO64/AIDA64 shared memory mappings are opened strictly read-only (`FILE_MAP_READ`).

## Verifying Releases & Provenance
Every tagged release publishes `SHA512SUMS.txt`, full source archives, and GitHub **SLSA Build Provenance Attestations** (`actions/attest-build-provenance`):

```bash
gh attestation verify WinPerfWidget-<version>-source.zip --repo kabronkline/winperfwidget
```

## Reporting a Vulnerability
Please report security issues privately via GitHub Security Advisories or email `kabronkline@gmail.com`.
