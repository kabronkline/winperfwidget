# Contributing to WinPerfWidget

Thank you for your interest in contributing to **WinPerfWidget**! This project is open source under the [MIT License](LICENSE).

## Prerequisites
- Windows 10 or Windows 11 (x64)
- [Rust](https://rustup.rs/) (`stable`, `x86_64-pc-windows-msvc`)
- Visual Studio C++ Build Tools (MSVC + Windows 10/11 SDK)
- Node.js (only needed to run `scripts/generate-icons.mjs` or `scripts/build-msix.mjs`)

## Local Workflow
```powershell
# Run unit tests
cargo test

# Build optimized static-CRT release binaries (tiny daemon + widget provider + ephemeral UI)
cargo build --release --target x86_64-pc-windows-msvc --no-default-features --bin winperfwidget --bin winperfwidget-widget
cargo build --release --target x86_64-pc-windows-msvc --features ui --bin winperfwidget-ui

# Verify zero non-inbox MSVC runtime DLL imports on all three binaries
powershell -ExecutionPolicy Bypass -File scripts\verify-win-imports.ps1 -Path target\x86_64-pc-windows-msvc\release\winperfwidget.exe
powershell -ExecutionPolicy Bypass -File scripts\verify-win-imports.ps1 -Path target\x86_64-pc-windows-msvc\release\winperfwidget-widget.exe
powershell -ExecutionPolicy Bypass -File scripts\verify-win-imports.ps1 -Path target\x86_64-pc-windows-msvc\release\winperfwidget-ui.exe

# Package MSIX for Microsoft Store
node scripts/build-msix.mjs --skip-build
```

## Guidelines
- Keep the resident daemon ultra-lightweight (avoid loading heavy GPU driver stacks, WebView2, or WMI polling into the background loop).
- Ensure `cargo test` and `cargo build --release --target x86_64-pc-windows-msvc` complete with **0 warnings**.
- Add unit tests for new parsers, config fields, or history aggregation logic.
