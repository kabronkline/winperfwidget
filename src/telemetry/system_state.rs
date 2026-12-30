use crate::model::{BatteryStatus, SystemStateSample};
use crate::telemetry::inventory::{reg_read_binary, reg_read_dword, reg_read_string};
use std::cell::RefCell;
use std::time::Duration;
use windows::core::{s, w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, WAIT_OBJECT_0};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegNotifyChangeKeyValue, RegOpenKeyExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_NOTIFY, KEY_SET_VALUE, REG_NOTIFY_CHANGE_LAST_SET,
    REG_SZ,
};
use windows::Win32::System::Threading::{
    CreateEventW, ResetEvent, WaitForMultipleObjects, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{
    AssocQueryStringW, ShellExecuteW, SHQueryUserNotificationState, ASSOCF_IS_PROTOCOL,
    ASSOCSTR_PROGID, QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Returns `true` when running inside a Microsoft Store MSIX package identity.
pub fn is_msix_packaged() -> bool {
    unsafe {
        if let Ok(k32) = GetModuleHandleW(w!("kernel32.dll")) {
            if let Some(proc) = GetProcAddress(k32, s!("GetCurrentPackageFullName")) {
                type FnGetCurrentPackageFullName = unsafe extern "system" fn(*mut u32, *mut u16) -> i32;
                let func: FnGetCurrentPackageFullName = std::mem::transmute(proc);
                let mut len: u32 = 0;
                let rc = func(&mut len, std::ptr::null_mut());
                // ERROR_SUCCESS (0) or ERROR_INSUFFICIENT_BUFFER (122) => packaged.
                if rc == 0 || rc == 122 {
                    return true;
                }
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let lower = exe.to_string_lossy().to_ascii_lowercase();
        return lower.contains("\\windowsapps\\") || lower.contains("/windowsapps/");
    }
    false
}

/// Opens a URL, `ms-settings:` URI, or local folder path cleanly without flashing a console window.
pub fn open_uri(target: &str) {
    let wide: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = ShellExecuteW(
            HWND::default(),
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Opens the Widgets board. Returns `false` if this PC has none.
pub fn open_widgets_board() -> bool {
    let has_board = has_protocol(w!("ms-widgetboard"));
    if has_board {
        open_uri("ms-widgetboard:");
    }
    has_board
}

/// Whether an app is there for links of this kind. Opening one without makes Windows ask for an app.
fn has_protocol(scheme: PCWSTR) -> bool {
    let mut len = 0;
    let found = unsafe {
        AssocQueryStringW(ASSOCF_IS_PROTOCOL, ASSOCSTR_PROGID, scheme, PCWSTR::null(), PWSTR::null(), &mut len)
    };
    found.is_ok() && len > 1
}

fn query_battery_status() -> BatteryStatus {
    unsafe {
        let mut sps = SYSTEM_POWER_STATUS::default();
        if GetSystemPowerStatus(&mut sps).is_err() {
            return BatteryStatus::default();
        }
        // BatteryFlag 128 = No system battery; 255 = Unknown status
        let no_battery = sps.BatteryFlag == 255 || (sps.BatteryFlag & 128) != 0;
        if no_battery {
            return BatteryStatus::default();
        }
        let ac_online = sps.ACLineStatus == 1;
        let charging = (sps.BatteryFlag & 8) != 0;
        let percent = if sps.BatteryLifePercent <= 100 {
            Some(sps.BatteryLifePercent)
        } else {
            None
        };
        let remaining_sec = if sps.BatteryLifeTime != u32::MAX {
            Some(sps.BatteryLifeTime)
        } else {
            None
        };
        BatteryStatus {
            present: true,
            ac_online,
            charging,
            percent,
            remaining_sec,
        }
    }
}

thread_local! {
    static THEME_NAME_CACHE: RefCell<(String, String)> = const { RefCell::new((String::new(), String::new())) };
}

fn clamp_u8(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

fn adjust_rgb(rgb: [u8; 3], factor: f32) -> [u8; 3] {
    if factor >= 1.0 {
        let t = (factor - 1.0).clamp(0.0, 1.0);
        [
            clamp_u8(rgb[0] as f32 + (255.0 - rgb[0] as f32) * t),
            clamp_u8(rgb[1] as f32 + (255.0 - rgb[1] as f32) * t),
            clamp_u8(rgb[2] as f32 + (255.0 - rgb[2] as f32) * t),
        ]
    } else {
        [
            clamp_u8(rgb[0] as f32 * factor),
            clamp_u8(rgb[1] as f32 * factor),
            clamp_u8(rgb[2] as f32 * factor),
        ]
    }
}

fn read_theme_display_name(path: &str) -> String {
    if path.is_empty() {
        return "Windows Default".to_string();
    }
    THEME_NAME_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if cache.0 == path {
            return cache.1.clone();
        }
        let mut name = "Custom Theme".to_string();
        if let Ok(content) = std::fs::read_to_string(path) {
            for line in content.lines() {
                if let Some(rest) = line.trim().strip_prefix("DisplayName=") {
                    let trimmed = rest.trim();
                    if !trimmed.is_empty() && !trimmed.starts_with('@') {
                        name = trimmed.to_string();
                        break;
                    }
                }
            }
        }
        if name == "Custom Theme" {
            if let Some(stem) = std::path::Path::new(path).file_stem() {
                name = stem.to_string_lossy().to_string();
            }
        }
        cache.0 = path.to_string();
        cache.1 = name.clone();
        name
    })
}

const PERSONALIZE_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const DWM_KEY: &str = r"Software\Microsoft\Windows\DWM";
const ACCENT_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent";
const THEMES_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes";
const TASKBAR_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const WIDGETS_POLICY_KEY: &str = r"SOFTWARE\Policies\Microsoft\Dsh";

/// Reports changes to one registry key.
struct KeyWatch {
    key: HKEY,
    changed: HANDLE,
    armed: bool,
}

impl KeyWatch {
    fn open(path: &str) -> Option<Self> {
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            // Reset by hand only, so that waiting for a change does not use it up.
            let changed = CreateEventW(None, true, false, PCWSTR::null()).ok()?;
            let mut watch = Self { key: HKEY::default(), changed, armed: false };
            RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(wide.as_ptr()), 0, KEY_NOTIFY, &mut watch.key)
                .is_ok()
                .then_some(watch)
        }
    }

    /// `true` when the key may have changed since the last call, and on the first one.
    fn take_change(&mut self) -> bool {
        // Arming a watch that is still pending would leak a wait, so only a spent one is renewed.
        if self.armed && unsafe { WaitForSingleObject(self.changed, 0) } != WAIT_OBJECT_0 {
            return false;
        }
        self.armed = unsafe {
            let _ = ResetEvent(self.changed);
            RegNotifyChangeKeyValue(self.key, false, REG_NOTIFY_CHANGE_LAST_SET, self.changed, true)
        }
        .is_ok();
        true
    }
}

impl Drop for KeyWatch {
    fn drop(&mut self) {
        unsafe {
            if !self.key.is_invalid() {
                let _ = RegCloseKey(self.key);
            }
            let _ = CloseHandle(self.changed);
        }
    }
}

/// Theme and taskbar settings change a few times a day at most, so they are re-read only when one
/// of the registry keys behind them reports a change.
pub struct SystemStateReader {
    /// Empty when any of the keys cannot be watched; the values are then read every time.
    watches: Vec<KeyWatch>,
    theme: SystemStateSample,
}

// SAFETY: registry and event handles may be used from any thread; the reader has a single owner.
unsafe impl Send for SystemStateReader {}

impl SystemStateReader {
    pub fn new() -> Self {
        Self::watching(&[PERSONALIZE_KEY, DWM_KEY, ACCENT_KEY, THEMES_KEY, TASKBAR_KEY])
    }

    fn watching(paths: &[&str]) -> Self {
        let watches: Option<Vec<_>> = paths.iter().map(|p| KeyWatch::open(p)).collect();
        Self { watches: watches.unwrap_or_default(), theme: SystemStateSample::default() }
    }

    /// Whether the theme values have to be read again. Renews every watch that has fired, before
    /// the caller reads, so that a change that lands in between is not missed.
    fn theme_changed(&mut self) -> bool {
        let mut changed = self.watches.is_empty();
        for watch in &mut self.watches {
            changed |= watch.take_change();
        }
        changed
    }

    pub fn sample(&mut self) -> SystemStateSample {
        if self.theme_changed() {
            self.theme = query_theme_state();
        }
        SystemStateSample {
            is_fullscreen: query_is_fullscreen(),
            battery: query_battery_status(),
            ..self.theme.clone()
        }
    }

    /// Waits until a watched setting changes, for `timeout` at most, and returns the new state then.
    /// Returns early without one if there is nothing to wait for.
    pub fn wait_for_change(&mut self, timeout: Duration) -> Option<SystemStateSample> {
        let events: Vec<HANDLE> = self.watches.iter().filter(|w| w.armed).map(|w| w.changed).collect();
        let fired = unsafe { WaitForMultipleObjects(&events, false, timeout.as_millis() as u32) };
        ((fired.0 as usize) < events.len()).then(|| self.sample())
    }
}

fn query_is_fullscreen() -> bool {
    unsafe {
        match SHQueryUserNotificationState() {
            Ok(state) => state == QUNS_RUNNING_D3D_FULL_SCREEN || state == QUNS_BUSY,
            Err(_) => false,
        }
    }
}

/// The theme and taskbar settings as they are now, without the values that change all the time.
pub fn query_theme_state() -> SystemStateSample {
    let personalize = PERSONALIZE_KEY;
    let sys_light = reg_read_dword(HKEY_CURRENT_USER, personalize, "SystemUsesLightTheme")
        .map(|v| v != 0)
        .unwrap_or(false);
    let apps_light = reg_read_dword(HKEY_CURRENT_USER, personalize, "AppsUseLightTheme")
        .map(|v| v != 0)
        .unwrap_or(true);
    let enable_transparency = reg_read_dword(HKEY_CURRENT_USER, personalize, "EnableTransparency")
        .map(|v| v != 0)
        .unwrap_or(true);
    let shell_color_prevalence = reg_read_dword(HKEY_CURRENT_USER, personalize, "ColorPrevalence")
        .map(|v| v != 0)
        .unwrap_or(false);

    let dwm_path = DWM_KEY;
    let titlebar_color_prevalence = reg_read_dword(HKEY_CURRENT_USER, dwm_path, "ColorPrevalence")
        .map(|v| v != 0)
        .unwrap_or(false);

    // DWM AccentColor is stored as ABGR DWORD: 0xAABBGGRR
    let accent_rgb = reg_read_dword(HKEY_CURRENT_USER, dwm_path, "AccentColor")
        .map(|abgr| [
            (abgr & 0xFF) as u8,
            ((abgr >> 8) & 0xFF) as u8,
            ((abgr >> 16) & 0xFF) as u8,
        ])
        .unwrap_or([0, 120, 212]);

    // Explorer\Accent\AccentPalette has 8 RGBA entries (32 bytes):
    // index 2 (bytes 8..11) = Light1, index 3 (12..15) = Base, index 4 (16..19) = Dark1.
    let (accent_light_rgb, accent_dark_rgb) = match reg_read_binary(
        HKEY_CURRENT_USER,
        ACCENT_KEY,
        "AccentPalette",
    ) {
        Some(b) if b.len() >= 20 => (
            [b[8], b[9], b[10]],
            [b[16], b[17], b[18]],
        ),
        _ => (adjust_rgb(accent_rgb, 1.25), adjust_rgb(accent_rgb, 0.78)),
    };

    // Windows shows the button unless the user (0) or a policy (0) has turned it off.
    let widgets_button = reg_read_dword(HKEY_CURRENT_USER, TASKBAR_KEY, "TaskbarDa") != Some(0)
        && reg_read_dword(HKEY_LOCAL_MACHINE, WIDGETS_POLICY_KEY, "AllowNewsAndInterests") != Some(0);

    let theme_path = reg_read_string(
        HKEY_CURRENT_USER,
        THEMES_KEY,
        "CurrentTheme",
    )
    .unwrap_or_default();
    let windows_theme_name = read_theme_display_name(&theme_path);

    SystemStateSample {
        system_light_theme: sys_light,
        apps_light_theme: apps_light,
        enable_transparency,
        shell_color_prevalence,
        titlebar_color_prevalence,
        widgets_button,
        accent_rgb,
        accent_light_rgb,
        accent_dark_rgb,
        windows_theme_name,
        ..Default::default()
    }
}

pub fn set_launch_at_startup(enable: bool) {
    // Inside Microsoft Store MSIX, StartupTask in AppxManifest.xml owns startup behavior.
    if is_msix_packaged() {
        return;
    }
    let subkey: Vec<u16> = r"Software\Microsoft\Windows\CurrentVersion\Run"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let value_name: Vec<u16> = "WinPerfWidget"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        )
        .is_err()
        {
            return;
        }
        if enable {
            if let Ok(exe) = std::env::current_exe() {
                let cmd = format!("\"{}\"", exe.to_string_lossy());
                let wide: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
                let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
                let _ = RegSetValueExW(hkey, PCWSTR(value_name.as_ptr()), 0, REG_SZ, Some(bytes));
            }
        } else {
            let _ = RegDeleteValueW(hkey, PCWSTR(value_name.as_ptr()));
        }
        let _ = RegCloseKey(hkey);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use windows::Win32::System::Registry::{RegCreateKeyW, RegDeleteKeyW, REG_DWORD};

    #[test]
    fn test_link_without_an_app_is_noticed() {
        assert!(has_protocol(w!("http")));
        assert!(!has_protocol(w!("wpw-no-such-link")));
    }

    fn set_value(key: HKEY, name: PCWSTR, value: u32) {
        let set = unsafe { RegSetValueExW(key, name, 0, REG_DWORD, Some(&value.to_le_bytes())) };
        assert!(set.is_ok());
    }

    #[test]
    fn test_theme_is_reread_only_after_a_watched_key_changes() {
        let paths = [0, 1].map(|n| format!(r"Software\WinPerfWidgetTest-{}-{n}", std::process::id()));
        let keys = paths.each_ref().map(|path| {
            let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
            let mut key = HKEY::default();
            assert!(unsafe { RegCreateKeyW(HKEY_CURRENT_USER, PCWSTR(wide.as_ptr()), &mut key) }.is_ok());
            key
        });

        let mut reader = SystemStateReader::watching(&[&paths[0], &paths[1]]);
        assert!(reader.theme_changed(), "the first read must always happen");
        assert!(!reader.theme_changed());
        // Each key keeps reporting, also after the other one has fired.
        for (round, &key) in [&keys[0], &keys[0], &keys[1], &keys[0], &keys[1]].iter().enumerate() {
            set_value(*key, w!("Value"), round as u32);
            assert!(reader.theme_changed(), "missed change {round}");
            assert!(!reader.theme_changed(), "change {round} was reported twice");
        }

        // Waiting ends with a change, also with one from before, and otherwise when the time is up.
        let (short, long) = (Duration::from_millis(30), Duration::from_secs(20));
        assert!(reader.wait_for_change(short).is_none());
        set_value(keys[1], w!("Value"), 10);
        let start = Instant::now();
        assert!(reader.wait_for_change(long).is_some());
        assert!(reader.wait_for_change(short).is_none(), "the change was reported twice");
        std::thread::scope(|scope| {
            let key = keys[0].0 as usize;
            scope.spawn(move || {
                std::thread::sleep(short);
                set_value(HKEY(key as *mut _), w!("Value"), 11);
            });
            assert!(reader.wait_for_change(long).is_some());
        });
        assert!(start.elapsed() < long / 2);

        let mut unwatched = SystemStateReader::watching(&[&paths[0], r"Software\WinPerfWidgetTest-none"]);
        assert!(unwatched.wait_for_change(long).is_none());
        assert!(start.elapsed() < long / 2, "there is nothing to wait for");
        assert!(unwatched.watches.is_empty());
        assert!(unwatched.theme_changed() && unwatched.theme_changed(), "must fall back to reading");

        for (path, key) in paths.iter().zip(keys) {
            let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
            unsafe {
                let _ = RegCloseKey(key);
                assert!(RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(wide.as_ptr())).is_ok());
            }
        }
    }

    #[test]
    fn test_msix_detection_does_not_panic() {
        let packaged = is_msix_packaged();
        // Local dev test runner is unpackaged
        assert!(!packaged);
    }
}
