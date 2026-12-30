use crate::model::MonitorInfo;
use windows::core::w;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, FindWindowW, GetWindowRect};

pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    let mut list: Vec<MonitorInfo> = Vec::new();
    unsafe extern "system" fn callback(
        hmon: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let list = &mut *(data.0 as *mut Vec<MonitorInfo>);
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hmon, &mut mi.monitorInfo).as_bool() {
            let mut dpi_x: u32 = 96;
            let mut dpi_y: u32 = 96;
            let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
            let r = mi.monitorInfo.rcMonitor;
            let w = mi.monitorInfo.rcWork;
            let end = mi
                .szDevice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(mi.szDevice.len());
            let name = String::from_utf16_lossy(&mi.szDevice[..end]);
            let primary = (mi.monitorInfo.dwFlags & 1) != 0;
            list.push(MonitorInfo {
                index: list.len(),
                name,
                x: r.left,
                y: r.top,
                width: r.right - r.left,
                height: r.bottom - r.top,
                work_x: w.left,
                work_y: w.top,
                work_w: w.right - w.left,
                work_h: w.bottom - w.top,
                dpi: dpi_x.max(96),
                primary,
            });
        }
        BOOL(1)
    }

    unsafe {
        let _ = EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(callback),
            LPARAM(&mut list as *mut _ as isize),
        );
    }
    list.sort_by_key(|m| (!m.primary, m.x, m.y));
    for (i, m) in list.iter_mut().enumerate() {
        m.index = i;
    }
    list
}

/// Returns the taskbar bounding rect in physical pixels for the given monitor.
pub fn taskbar_rect_for_monitor(mon: &MonitorInfo) -> (i32, i32, i32, i32) {
    if mon.primary {
        unsafe {
            if let Ok(hwnd) = FindWindowW(w!("Shell_TrayWnd"), None) {
                let mut r = RECT::default();
                if GetWindowRect(hwnd, &mut r).is_ok() && r.right > r.left && r.bottom > r.top {
                    return (r.left, r.top, r.right, r.bottom);
                }
            }
        }
    }
    // Infer taskbar from monitor bounds vs work area
    if mon.work_h < mon.height && mon.work_y == mon.y {
        // Bottom taskbar
        (mon.x, mon.work_y + mon.work_h, mon.x + mon.width, mon.y + mon.height)
    } else if mon.work_h < mon.height && mon.work_y > mon.y {
        // Top taskbar
        (mon.x, mon.y, mon.x + mon.width, mon.work_y)
    } else if mon.work_w < mon.width && mon.work_x == mon.x {
        // Right taskbar
        (mon.work_x + mon.work_w, mon.y, mon.x + mon.width, mon.y + mon.height)
    } else if mon.work_w < mon.width && mon.work_x > mon.x {
        // Left taskbar
        (mon.x, mon.y, mon.work_x, mon.y + mon.height)
    } else {
        // Default 48px scaled bottom bar
        let h = ((48.0 * (mon.dpi as f32 / 96.0)).round() as i32).max(36);
        (mon.x, mon.y + mon.height - h, mon.x + mon.width, mon.y + mon.height)
    }
}

/// The taskbar's own items that the pill has to keep clear of, in physical screen pixels.
#[derive(Debug, Clone, Copy, Default)]
pub struct TaskbarItems {
    /// Left and right edge of the Start button.
    pub start: Option<(i32, i32)>,
    /// Left edge of the tray.
    pub tray: Option<i32>,
}

/// Place of a window, if it is on the monitor.
fn rect_on(mon: &MonitorInfo, hwnd: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
    let on_monitor = r.left < mon.x + mon.width && r.right > mon.x && r.top < mon.y + mon.height && r.bottom > mon.y;
    (on_monitor && r.right > r.left).then_some(r)
}

/// The taskbar of the monitor, if it has one.
pub fn taskbar_window(mon: &MonitorInfo) -> Option<HWND> {
    let class = if mon.primary { w!("Shell_TrayWnd") } else { w!("Shell_SecondaryTrayWnd") };
    let mut bar = HWND::default();
    while let Ok(next) = unsafe { FindWindowExW(HWND::default(), bar, class, None) } {
        bar = next;
        if rect_on(mon, bar).is_some() {
            return Some(bar);
        }
    }
    None
}

/// `None` when the monitor has no taskbar.
///
/// Explorer keeps a window for each of the two where it draws them. It also has one for the app
/// icons, but that one ends far too early to be of use.
pub fn taskbar_items(mon: &MonitorInfo) -> Option<TaskbarItems> {
    let bar = taskbar_window(mon)?;
    let item = |class| rect_on(mon, unsafe { FindWindowExW(bar, HWND::default(), class, None) }.ok()?);
    Some(TaskbarItems {
        start: item(w!("Start")).map(|r| (r.left, r.right)),
        tray: item(w!("TrayNotifyWnd")).map(|r| r.left),
    })
}

#[allow(dead_code)]
pub fn apply_win11_window_style(hwnd: HWND, dark_mode: bool) {
    unsafe {
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const _,
            std::mem::size_of_val(&corner) as u32,
        );
        let dark: i32 = if dark_mode { 1 } else { 0 };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const _ as *const _,
            std::mem::size_of_val(&dark) as u32,
        );
    }
}
