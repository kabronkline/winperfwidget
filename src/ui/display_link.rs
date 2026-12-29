//! How the picture gets from the graphics card to each monitor: the kind of connection, what is sent, and
//! what the link can carry. Windows tells the signal, the monitor's EDID tells the limits of an HDMI input,
//! and NVIDIA's driver tells the speed of a DisplayPort link.

use crate::telemetry::inventory::reg_read_binary;
use std::ffi::c_void;
use windows::core::{s, w, PCWSTR};
use windows::Win32::Devices::Display::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;

pub struct DisplayLink {
    pub monitor: String,
    /// The graphics card that drives the monitor.
    pub adapter: String,
    /// Label and text of each line on the GPU page.
    pub rows: Vec<(&'static str, String)>,
}

struct Signal {
    connector: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY,
    width: u32,
    height: u32,
    hz: f64,
    /// Pixels per second, including the pause after each line and picture.
    pixel_rate: f64,
    encoding: DISPLAYCONFIG_COLOR_ENCODING,
    bits: u32,
    hdr: bool,
}

/// The limits of a monitor's HDMI input. Zero where the monitor does not tell.
#[derive(Debug, Default, PartialEq)]
struct HdmiInput {
    /// Speed of the older way of sending (TMDS).
    tmds_mhz: u32,
    /// Speed of the way that came with HDMI 2.1 (FRL).
    frl_gbps: u32,
}

/// As defined by NVIDIA (NV_DISPLAY_PORT_INFO_V1).
#[repr(C)]
#[derive(Default)]
struct DpInfo {
    version: u32,
    dpcd_version: u32,
    max_rate: u32,
    max_lanes: u32,
    rate: u32,
    lanes: u32,
    color: [u32; 4],
    flags: u32,
}

pub fn read_display_links() -> Vec<DisplayLink> {
    let (mut path_count, mut mode_count) = (0, 0);
    unsafe {
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count).is_err() {
            return Vec::new();
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        let read = QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        );
        if read.is_err() {
            return Vec::new();
        }
        paths.truncate(path_count as usize);
        modes.truncate(mode_count as usize);
        paths.iter().filter_map(|p| read_link(p, &modes)).collect()
    }
}

unsafe fn read_link(path: &DISPLAYCONFIG_PATH_INFO, modes: &[DISPLAYCONFIG_MODE_INFO]) -> Option<DisplayLink> {
    let target = &path.targetInfo;
    let mode = modes.get(target.Anonymous.modeInfoIdx as usize)?;
    if mode.infoType != DISPLAYCONFIG_MODE_INFO_TYPE_TARGET {
        return None;
    }
    let video = mode.Anonymous.targetMode.targetVideoSignalInfo;

    let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
    source.header = request::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, path.sourceInfo.adapterId, path.sourceInfo.id);
    DisplayConfigGetDeviceInfo(&mut source.header);
    let mut name = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
    name.header = request::<DISPLAYCONFIG_TARGET_DEVICE_NAME>(DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, target.adapterId, target.id);
    DisplayConfigGetDeviceInfo(&mut name.header);
    let mut color = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO::default();
    color.header = request::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, target.adapterId, target.id);
    let color_known = DisplayConfigGetDeviceInfo(&mut color.header) == 0;

    let signal = Signal {
        connector: target.outputTechnology,
        width: video.activeSize.cx,
        height: video.activeSize.cy,
        hz: video.vSyncFreq.Numerator as f64 / video.vSyncFreq.Denominator.max(1) as f64,
        pixel_rate: video.pixelRate as f64,
        encoding: color.colorEncoding,
        bits: if color_known { color.bitsPerColorChannel } else { 0 },
        // Bit 1: advanced color is on. Bit 2: only for the color management of a normal picture.
        hdr: color_known && color.Anonymous.value & 0b110 == 0b010,
    };
    let edid = edid_key(&text(&name.monitorDevicePath)).and_then(|key| reg_read_binary(HKEY_LOCAL_MACHINE, &key, "EDID"));
    let is_displayport = matches!(
        signal.connector,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EXTERNAL
            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_USB_TUNNEL
    );
    let dp = if is_displayport { nvidia_dp_info(&text(&source.viewGdiDeviceName)) } else { None };

    let monitor = text(&name.monitorFriendlyDeviceName);
    Some(DisplayLink {
        monitor: if monitor.is_empty() { "Monitor".into() } else { monitor },
        adapter: adapter_name(&source.viewGdiDeviceName),
        rows: describe(&signal, &edid.map(|e| hdmi_input(&e)).unwrap_or_default(), dp.as_ref()),
    })
}

fn request<T>(kind: DISPLAYCONFIG_DEVICE_INFO_TYPE, adapter: windows::Win32::Foundation::LUID, id: u32) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: kind, size: std::mem::size_of::<T>() as u32, adapterId: adapter, id }
}

fn text(utf16: &[u16]) -> String {
    let end = utf16.iter().position(|&c| c == 0).unwrap_or(utf16.len());
    String::from_utf16_lossy(&utf16[..end]).trim().to_string()
}

/// The name of the graphics card behind a display such as `\\.\DISPLAY1`.
fn adapter_name(display: &[u16]) -> String {
    let display = text(display);
    (0..)
        .map_while(|i| {
            let mut device = DISPLAY_DEVICEW { cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
            unsafe { EnumDisplayDevicesW(PCWSTR::null(), i, &mut device, 0) }.as_bool().then_some(device)
        })
        .find(|device| text(&device.DeviceName) == display)
        .map(|device| text(&device.DeviceString))
        .unwrap_or_default()
}

/// Where Windows keeps the EDID of the monitor with a path like `\\?\DISPLAY#ABC1234#5&1&0&UID1#{…}`.
fn edid_key(device_path: &str) -> Option<String> {
    let mut parts = device_path.strip_prefix(r"\\?\DISPLAY#")?.split('#');
    let (model, instance) = (parts.next()?, parts.next()?);
    Some(format!(r"SYSTEM\CurrentControlSet\Enum\DISPLAY\{model}\{instance}\Device Parameters"))
}

fn hdmi_input(edid: &[u8]) -> HdmiInput {
    let mut input = HdmiInput::default();
    for block in edid.chunks_exact(128).skip(1).filter(|b| b[0] == 2) {
        let mut rest = block.get(4..block[2] as usize).unwrap_or_default();
        while let Some((&head, tail)) = rest.split_first() {
            let (data, next) = tail.split_at((head as usize & 31).min(tail.len()));
            rest = next;
            match (head >> 5, data) {
                // HDMI 1.x
                (3, [0x03, 0x0C, 0x00, _, _, _, tmds, ..]) => input.tmds_mhz = input.tmds_mhz.max(*tmds as u32 * 5),
                // HDMI 2.x, in one of two places
                (3, [0xD8, 0x5D, 0xC4, _, tmds, _, frl, ..]) | (7, [0x79, _, _, _, tmds, _, frl, ..]) => {
                    input.tmds_mhz = input.tmds_mhz.max(*tmds as u32 * 5);
                    input.frl_gbps = [0, 9, 18, 24, 32, 40, 48].get(*frl as usize >> 4).copied().unwrap_or(48);
                }
                _ => {}
            }
        }
    }
    input
}

fn describe(signal: &Signal, hdmi: &HdmiInput, dp: Option<&DpInfo>) -> Vec<(&'static str, String)> {
    let mhz = signal.pixel_rate / 1e6;
    let (color, values_per_pixel) = match signal.encoding {
        DISPLAYCONFIG_COLOR_ENCODING_RGB => ("RGB", 3.0),
        DISPLAYCONFIG_COLOR_ENCODING_YCBCR444 => ("YCbCr 4:4:4", 3.0),
        DISPLAYCONFIG_COLOR_ENCODING_YCBCR422 => ("YCbCr 4:2:2", 2.0),
        DISPLAYCONFIG_COLOR_ENCODING_YCBCR420 => ("YCbCr 4:2:0", 1.5),
        _ => ("", 0.0),
    };
    let gbps = signal.pixel_rate * signal.bits as f64 * values_per_pixel / 1e9;

    let mut accepts = None;
    let mut link = None;
    // How much picture data the link carries at most, if known.
    let mut room = f64::INFINITY;
    let connection = match signal.connector {
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI => {
            if hdmi.frl_gbps > 0 {
                accepts = Some(format!("HDMI 2.1, up to {} Gbps", hdmi.frl_gbps));
            } else if hdmi.tmds_mhz > 0 {
                let version = if hdmi.tmds_mhz > 340 { "2.0" } else { "1.x" };
                accepts = Some(format!("HDMI {version}, up to {:.1} Gbps", hdmi.tmds_mhz as f64 * 0.03));
            }
            // The older ways of sending end at 340 and 600 MHz, so a faster signal tells the version. The
            // color format counts too, except for 4:2:2, which always takes the space of 8 bits.
            let tmds_mhz = match signal.encoding {
                DISPLAYCONFIG_COLOR_ENCODING_YCBCR422 => mhz,
                DISPLAYCONFIG_COLOR_ENCODING_YCBCR420 => mhz * signal.bits as f64 / 16.0,
                _ => mhz * signal.bits.max(8) as f64 / 8.0,
            };
            if tmds_mhz > 600.0 {
                if hdmi.frl_gbps > 0 {
                    room = hdmi.frl_gbps as f64 * 16.0 / 18.0;
                }
                "HDMI 2.1".to_string()
            } else if tmds_mhz > 340.0 {
                "HDMI 2.0 or newer".to_string()
            } else {
                "HDMI".to_string()
            }
        }
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EXTERNAL
        | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
        | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_USB_TUNNEL => {
            let mut name = "DisplayPort".to_string();
            if let Some(dp) = dp {
                if matches!(dp.dpcd_version >> 4, 1 | 2) {
                    name += &format!(" {}.{}", dp.dpcd_version >> 4, dp.dpcd_version & 15);
                }
                if let Some(rate) = dp_lane_gbps(dp.rate) {
                    let total = rate * dp.lanes as f64;
                    link = Some(format!("{} lanes × {rate:.2} Gbps = {total:.1} Gbps", dp.lanes));
                    room = total * 0.8;
                }
                if let Some(rate) = dp_lane_gbps(dp.max_rate) {
                    accepts = Some(format!("Up to {} lanes × {rate:.2} Gbps", dp.max_lanes));
                }
            }
            match signal.connector {
                DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED => name + " (built-in screen)",
                DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_USB_TUNNEL => name + " over USB4",
                _ => name,
            }
        }
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DVI => "DVI".into(),
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HD15 => "VGA".into(),
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL => "Built-in screen".into(),
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_MIRACAST => "Wireless (Miracast)".into(),
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_WIRED | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_VIRTUAL => "USB or virtual display".into(),
        _ => "Other".into(),
    };

    let hz = format!("{:.2}", signal.hz);
    let mut rows = vec![
        ("Connection:", connection),
        ("Picture:", format!("{} × {} at {} Hz", signal.width, signal.height, hz.trim_end_matches('0').trim_end_matches('.'))),
    ];
    if gbps > 0.0 {
        let hdr = if signal.hdr { ", HDR" } else { "" };
        rows.push(("Color:", format!("{color}, {} bits per channel{hdr}", signal.bits)));
        // Compression (DSC) is not reported, but beyond the room of the link there is no other way.
        let compressed = if gbps > room { ", sent compressed (DSC)" } else { "" };
        rows.push(("Picture data rate:", format!("{gbps:.1} Gbps{compressed}")));
    }
    rows.extend(link.map(|l| ("Link speed:", l)));
    rows.extend(accepts.map(|a| ("Monitor accepts:", a)));
    rows
}

/// Speed of a DisplayPort lane from the value that the link uses for it.
fn dp_lane_gbps(rate: u32) -> Option<f64> {
    matches!(rate, 0x06 | 0x08 | 0x09 | 0x0A | 0x0C | 0x10 | 0x14 | 0x1E).then(|| rate as f64 * 0.27)
}

/// Asks NVIDIA's driver. Other makers have no such function, or their own one.
fn nvidia_dp_info(display: &str) -> Option<DpInfo> {
    type Query = unsafe extern "C" fn(u32) -> *const c_void;
    unsafe {
        let module = LoadLibraryExW(w!("nvapi64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let query: Query = std::mem::transmute(GetProcAddress(module, s!("nvapi_QueryInterface"))?);
        let function = |id: u32| Some(query(id)).filter(|f| !f.is_null());
        let initialize: unsafe extern "C" fn() -> i32 = std::mem::transmute(function(0x0150_E828)?);
        let display_id: unsafe extern "C" fn(*const u8, *mut u32) -> i32 = std::mem::transmute(function(0xAE45_7190)?);
        let dp_info: unsafe extern "C" fn(*const c_void, u32, *mut DpInfo) -> i32 = std::mem::transmute(function(0xC64F_F367)?);

        let name = format!("{display}\0");
        let mut id = 0;
        if initialize() != 0 || display_id(name.as_ptr(), &mut id) != 0 {
            return None;
        }
        let mut info = DpInfo { version: std::mem::size_of::<DpInfo>() as u32 | 1 << 16, ..Default::default() };
        let is_dp = dp_info(std::ptr::null(), id, &mut info) == 0 && info.flags & 1 == 1;
        is_dp.then_some(info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signal(connector: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY, width: u32, height: u32, hz: f64, mhz: f64) -> Signal {
        Signal { connector, width, height, hz, pixel_rate: mhz * 1e6, encoding: DISPLAYCONFIG_COLOR_ENCODING_RGB, bits: 8, hdr: false }
    }

    fn row<'a>(rows: &'a [(&str, String)], label: &str) -> &'a str {
        rows.iter().find(|r| r.0 == label).map_or("", |r| &r.1)
    }

    fn edid(blocks: &[&[u8]]) -> Vec<u8> {
        let mut e = vec![0; 256];
        let data = blocks.concat();
        e[128] = 2;
        e[130] = 4 + data.len() as u8;
        e[132..132 + data.len()].copy_from_slice(&data);
        e
    }

    #[test]
    fn test_hdmi_input_from_edid() {
        let old: &[u8] = &[0x67, 0x03, 0x0C, 0x00, 0x10, 0x00, 0x00, 60];
        let hdmi_20: &[u8] = &[0x67, 0xD8, 0x5D, 0xC4, 1, 120, 0x80, 0x00];
        let hdmi_21: &[u8] = &[0x67, 0xD8, 0x5D, 0xC4, 1, 120, 0x80, 0x63];
        let hdmi_21_other_place: &[u8] = &[0xE8, 0x79, 0, 0, 1, 120, 0x80, 0x43, 0];
        assert_eq!(hdmi_input(&edid(&[old])), HdmiInput { tmds_mhz: 300, frl_gbps: 0 });
        assert_eq!(hdmi_input(&edid(&[old, hdmi_20])), HdmiInput { tmds_mhz: 600, frl_gbps: 0 });
        assert_eq!(hdmi_input(&edid(&[old, hdmi_21])), HdmiInput { tmds_mhz: 600, frl_gbps: 48 });
        assert_eq!(hdmi_input(&edid(&[hdmi_21_other_place])), HdmiInput { tmds_mhz: 600, frl_gbps: 32 });
    }

    #[test]
    fn test_damaged_edid_is_harmless() {
        assert_eq!(hdmi_input(&[]), HdmiInput::default());
        let mut e = edid(&[&[0x67, 0xD8, 0x5D, 0xC4, 1, 120, 0x80, 0x63]]);
        for end in [0, 1, 3, 4, 5, 9, 127, 255] {
            e[130] = end;
            hdmi_input(&e);
        }
        hdmi_input(&vec![0xFF; 300]);
        hdmi_input(&vec![2; 256]);
    }

    #[test]
    fn test_hdmi_version_follows_from_the_signal() {
        let monitor = HdmiInput { tmds_mhz: 600, frl_gbps: 48 };
        let fast = describe(&signal(DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI, 3440, 1440, 240.085, 1399.31), &monitor, None);
        assert_eq!(row(&fast, "Connection:"), "HDMI 2.1");
        assert_eq!(row(&fast, "Picture data rate:"), "33.6 Gbps");
        assert_eq!(row(&fast, "Monitor accepts:"), "HDMI 2.1, up to 48 Gbps");

        let uhd60 = signal(DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI, 3840, 2160, 60.0, 594.0);
        assert_eq!(row(&describe(&uhd60, &monitor, None), "Connection:"), "HDMI 2.0 or newer");
        assert_eq!(row(&describe(&uhd60, &monitor, None), "Picture:"), "3840 × 2160 at 60 Hz");
        // 10 bits take more than HDMI 2.0 has.
        assert_eq!(row(&describe(&Signal { bits: 10, ..uhd60 }, &monitor, None), "Connection:"), "HDMI 2.1");

        let full_hd = describe(&signal(DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI, 1920, 1080, 59.94, 148.35), &HdmiInput { tmds_mhz: 340, frl_gbps: 0 }, None);
        assert_eq!(row(&full_hd, "Connection:"), "HDMI");
        assert_eq!(row(&full_hd, "Picture:"), "1920 × 1080 at 59.94 Hz");
        assert_eq!(row(&full_hd, "Monitor accepts:"), "HDMI 1.x, up to 10.2 Gbps");
    }

    #[test]
    fn test_displayport_link() {
        let dp = DpInfo { dpcd_version: 0x14, max_rate: 0x1E, max_lanes: 4, rate: 0x1E, lanes: 4, flags: 1, ..Default::default() };
        let port = DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EXTERNAL;
        let qhd = describe(&signal(port, 2560, 1440, 144.0, 586.0), &HdmiInput::default(), Some(&dp));
        assert_eq!(row(&qhd, "Connection:"), "DisplayPort 1.4");
        assert_eq!(row(&qhd, "Link speed:"), "4 lanes × 8.10 Gbps = 32.4 Gbps");
        assert_eq!(row(&qhd, "Picture data rate:"), "14.1 Gbps");
        let uhd240 = describe(&signal(port, 3840, 2160, 240.0, 2100.0), &HdmiInput::default(), Some(&dp));
        assert_eq!(row(&uhd240, "Picture data rate:"), "50.4 Gbps, sent compressed (DSC)");
        // Without NVIDIA's driver, or with a value that is not known here
        let plain = describe(&signal(port, 2560, 1440, 144.0, 586.0), &HdmiInput::default(), None);
        assert_eq!((row(&plain, "Connection:"), row(&plain, "Link speed:")), ("DisplayPort", ""));
        let unknown = describe(&signal(port, 2560, 1440, 144.0, 586.0), &HdmiInput::default(), Some(&DpInfo { rate: 0x99, ..Default::default() }));
        assert_eq!(row(&unknown, "Link speed:"), "");
    }

    #[test]
    fn test_edid_key() {
        assert_eq!(
            edid_key(r"\\?\DISPLAY#ABC1234#5&1f&0&UID4352#{e6f07b5f}").as_deref(),
            Some(r"SYSTEM\CurrentControlSet\Enum\DISPLAY\ABC1234\5&1f&0&UID4352\Device Parameters")
        );
        assert_eq!(edid_key("something else"), None);
    }
}
