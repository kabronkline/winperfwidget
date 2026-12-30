# Microsoft Store MSIX Guide for WinPerfWidget

WinPerfWidget is distributed exclusively through the **Microsoft Store**, providing **$0 free Microsoft-managed code signing**, zero SmartScreen warnings, and automatic updates through Windows.

---

## 1. Partner Center Product Identity

Configure these values on your reserved **WinPerfWidget** product in [Microsoft Partner Center](https://partner.microsoft.com/dashboard) (matching the same publisher account as DeskBridge Support):

- **Reserved App Name (`displayName`):** `WinPerfWidget`
- **`Package/Identity/Name` (`MS_STORE_IDENTITY_NAME`):** `KabronKline.WinPerfWidget`
- **`Package/Identity/Publisher` (`MS_STORE_PUBLISHER`):** `CN=2C067164-5F88-4758-90C3-1681DB9B1A67`
- **`Package/Properties/PublisherDisplayName` (`MS_STORE_PUBLISHER_DISPLAY_NAME`):** `Kabron Kline`
- **Package Family Name (PFN):** `KabronKline.WinPerfWidget_j8tm7hh1nfwf4`
- **Store ID (`MS_STORE_APP_ID`):** `9PGWNKCT78K6`
- **Store Web URL:** `https://apps.microsoft.com/detail/9PGWNKCT78K6`
- **Store Protocol URL:** `ms-windows-store://pdp/?productid=9PGWNKCT78K6`
- **Privacy Policy URL:** `https://github.com/kabronkline/winperfwidget/blob/main/PRIVACY.md`
- **Support / Website URL:** `https://github.com/kabronkline/winperfwidget`

---

## 2. Building Locally

```powershell
# 1. Build static-CRT release binaries (tiny daemon + widget provider + ephemeral UI)
cargo build --release --target x86_64-pc-windows-msvc --no-default-features --bin winperf --bin winperf-widget
cargo build --release --target x86_64-pc-windows-msvc --features ui --bin winperf-ui

# 2. Verify zero forbidden MSVC runtime DLL imports on all three binaries
powershell -ExecutionPolicy Bypass -File scripts\verify-win-imports.ps1 -Path target\x86_64-pc-windows-msvc\release\winperf.exe
powershell -ExecutionPolicy Bypass -File scripts\verify-win-imports.ps1 -Path target\x86_64-pc-windows-msvc\release\winperf-widget.exe
powershell -ExecutionPolicy Bypass -File scripts\verify-win-imports.ps1 -Path target\x86_64-pc-windows-msvc\release\winperf-ui.exe

# 3. Package unsigned MSIX & Partner Center .msixupload bundle
node scripts/build-msix.mjs --skip-build
```

Outputs:
- `release\WinPerfWidget-<version>-win-x64.msixupload` *(upload this to Partner Center)*
- `release\WinPerfWidget-<version>-win-x64.msix`

> **Do not sign** the `.msix` or `.msixupload` before uploading to Partner Center. Microsoft re-signs the package upon certification.

---

## 3. Local Validation & Dev Sideload Testing

### Windows App Certification Kit (WACK)
```powershell
& "${env:ProgramFiles(x86)}\Windows Kits\10\App Certification Kit\appcert.exe" test `
  -apptype desktopconverterapp `
  -packagepath "E:\projects\winperfwidget\release\WinPerfWidget-1.0.0-win-x64.msix" `
  -reportoutputpath "E:\projects\winperfwidget\release\wack-report.xml"
```

### Local Sideload Testing (Dev Only)
```powershell
powershell -ExecutionPolicy Bypass -File scripts\test-msix-local.ps1
```

### Trying the Widget in the Widgets Board (Dev Only)
With Developer Mode on, Windows installs the unpacked package without a certificate. The other name keeps it apart from the Store version.
```powershell
node scripts/build-msix.mjs --skip-build --skip-upload-bundle --identity-name=KabronKline.WinPerfWidget.Dev
Add-AppxPackage -Register release\msix-stage\AppxManifest.xml

# Pin "Performance" in the board (Win+W, "Add widgets"). If it is missing, sign out and in once: the running
# Widgets service can miss a new app. When done:
Get-AppxPackage KabronKline.WinPerfWidget.Dev | Remove-AppxPackage
```

---

## 4. Partner Center Certification Notes (`runFullTrust`)

Paste into **Notes for certification** when submitting:

```text
WinPerfWidget is an open-source (MIT), 100% local Windows 11 taskbar performance monitor and historical telemetry studio written in pure native Rust.

Why runFullTrust is required:
1. WinPerfWidget is a native Win32/Direct2D/Direct3D desktop application packaged via Windows Desktop Bridge, which requires runFullTrust.
2. It uses standard documented user-mode Windows APIs (PDH, GlobalMemoryStatusEx, GetPerformanceInfo, GetLogicalProcessorInformationEx, GetSystemFirmwareTable, GetIfTable2, GetSystemPowerStatus, and optional nvml.dll) plus read-only local shared-memory bridges (HWiNFO64 / AIDA64) if the user enables them.
3. No kernel drivers, no global input hooks, no privilege elevation (runs asInvoker), no ads, and zero outbound network requests.
4. On first launch, the full Performance & History Studio window opens automatically alongside the taskbar pill. StartupTask (WinPerfWidgetStartup) is disabled by default (Enabled="false") so the user explicitly opts in via Windows Startup Apps.
5. The package has a widget for the Windows 11 Widgets board. Its provider (winperf-widget.exe) is an out-of-process COM server that Windows starts for the board. It takes readings only while the board shows the widget, and ends a minute later.

How reviewers can test the app:
1. Launch the app, which the Start menu lists as "Performance" — live readings appear on the taskbar and the full Performance & History Studio opens on first launch.
2. Click the readings on the taskbar to open the Windows Widgets board (they are hidden while Widgets is turned off in the Windows taskbar settings; "Show on Taskbar" in the tray menu shows them anyway), click the tray icon to toggle the compact quick view, or browse Overview, CPU, Memory, Disk, Network, GPU, Sensors & Firmware, History & Compare, Processes, and Customize tabs.
3. Deep links such as winperfwidget://tab/sensors open directly to the requested tab.
4. On Windows 11, open the Widgets board (Win+W), choose "Add widgets" and pin "Performance". If it is not listed, sign out and in once, because the Widgets service of Windows can miss a new app. It shows live CPU, memory, GPU, network and disk readings in three sizes (the large one also lists the busiest processes), and a click on a chart opens it in the Performance & History Studio.
5. Right-click the readings on the taskbar or the system tray icon and choose "Quit" to exit cleanly.
```

---

## 5. Automated Microsoft Store Publishing via GitHub Actions

Microsoft requires the **very first submission** of a new Store listing to be uploaded once manually in Partner Center. For every subsequent release (`git tag v1.0.1 && git push origin v1.0.1`), `.github/workflows/release.yml` automatically submits the new `.msixupload` using `msstore publish` once these secrets are set on the **`release` environment**:

```powershell
# Already configured for kabronkline/winperfwidget (same Partner Center publisher as DeskBridge):
gh secret set MS_STORE_IDENTITY_NAME          --repo kabronkline/winperfwidget --env release --body "KabronKline.WinPerfWidget"
gh secret set MS_STORE_PUBLISHER              --repo kabronkline/winperfwidget --env release --body "CN=2C067164-5F88-4758-90C3-1681DB9B1A67"
gh secret set MS_STORE_PUBLISHER_DISPLAY_NAME --repo kabronkline/winperfwidget --env release --body "Kabron Kline"
gh secret set MS_STORE_APP_ID                 --repo kabronkline/winperfwidget --env release --body "9PGWNKCT78K6"
gh secret set PARTNER_CENTER_SELLER_ID        --repo kabronkline/winperfwidget --env release --body "98026120"

# Add the 3 Microsoft Entra ID secrets for automated future submissions (v1.0.1+):
gh secret set PARTNER_CENTER_TENANT_ID        --repo kabronkline/winperfwidget --env release
gh secret set PARTNER_CENTER_CLIENT_ID        --repo kabronkline/winperfwidget --env release
gh secret set PARTNER_CENTER_CLIENT_SECRET    --repo kabronkline/winperfwidget --env release
```
