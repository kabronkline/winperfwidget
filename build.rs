fn main() {
    #[cfg(target_os = "windows")]
    {
        let features = std::env::var("CARGO_CFG_TARGET_FEATURE").unwrap_or_default();
        let profile = std::env::var("PROFILE").unwrap_or_default();
        if profile == "release" && !features.split(',').any(|f| f.trim() == "crt-static") {
            println!(
                "cargo:warning=Building Windows release without +crt-static; clean Windows hosts may lack VCRUNTIME140.dll"
            );
        }
        let mut res = winresource::WindowsResource::new();
        res.set_icon("icons/icon.ico");
        res.set("ProductName", "WinPerfWidget");
        res.set("CompanyName", "Kabron Kline");
        res.set(
            "FileDescription",
            "WinPerfWidget — Windows 11 Taskbar Performance & History Studio",
        );
        res.set("InternalName", "winperfwidget");
        res.set("OriginalFilename", "winperfwidget.exe");
        res.set("LegalCopyright", "Copyright (c) 2026 Kabron Kline (MIT License)");
        res.set_manifest(
            r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>"#,
        );
        // Shrink default heap & main thread stack reserve on the resident daemon only
        // (1 MB -> 64 KB heap / 128 KB stack) without affecting winperfwidget-ui.exe.
        println!("cargo:rustc-link-arg-bin=winperfwidget=/HEAP:65536,4096");
        println!("cargo:rustc-link-arg-bin=winperfwidget=/STACK:131072,4096");
        res.compile().expect("Failed to compile Windows resources");
    }
}
