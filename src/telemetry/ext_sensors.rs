use crate::model::{ExternalSensorReading, SensorCategory};
use std::ptr;
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    PropertyStandardQuery, IOCTL_STORAGE_QUERY_PROPERTY, STORAGE_PROPERTY_QUERY,
};
use windows::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ,
};

const STORAGE_DEVICE_TEMPERATURE_PROPERTY: i32 = 54;
const GENERIC_READ_ACCESS: u32 = 0x8000_0000;

#[repr(C, packed)]
#[derive(Copy, Clone)]
struct HwInfoSharedMem2 {
    dw_signature: u32,
    dw_version: u32,
    dw_revision: u32,
    ull_polling_time: i64,
    dw_offset_of_sensor_section: u32,
    dw_size_of_sensor_element: u32,
    dw_num_sensor_elements: u32,
    dw_offset_of_reading_section: u32,
    dw_size_of_reading_element: u32,
    dw_num_reading_elements: u32,
}

#[repr(C, packed)]
#[derive(Copy, Clone)]
struct HwInfoSensorElement {
    dw_sensor_id: u32,
    dw_sensor_inst: u32,
    sz_sensor_name_orig: [u8; 128],
    sz_sensor_name_user: [u8; 128],
}

#[repr(C, packed)]
#[derive(Copy, Clone)]
struct HwInfoReadingElement316 {
    t_reading: u32,
    dw_sensor_index: u32,
    dw_reading_id: u32,
    sz_label_orig: [u8; 128],
    sz_label_user: [u8; 128],
    sz_unit: [u8; 16],
    value: f64,
    value_min: f64,
    value_max: f64,
    value_avg: f64,
}

#[repr(C, packed)]
#[derive(Copy, Clone)]
struct HwInfoReadingElement312 {
    dw_sensor_index: u32,
    dw_reading_id: u32,
    sz_label_orig: [u8; 128],
    sz_label_user: [u8; 128],
    sz_unit: [u8; 16],
    value: f64,
    value_min: f64,
    value_max: f64,
    value_avg: f64,
}

fn cstr_bytes(arr: &[u8]) -> String {
    let end = arr.iter().position(|&b| b == 0).unwrap_or(arr.len());
    String::from_utf8_lossy(&arr[..end]).trim().to_string()
}

fn classify_unit(unit: &str, label: &str) -> SensorCategory {
    let u = unit.trim().to_lowercase();
    let l = label.to_lowercase();
    if u.contains("rpm") {
        SensorCategory::Fan
    } else if u == "°c" || u == "c" || u == "°f" || u == "f" || u.contains("deg") {
        SensorCategory::Temperature
    } else if u == "v" || u == "mv" {
        SensorCategory::Voltage
    } else if u == "w" || u == "mw" {
        SensorCategory::Power
    } else if u == "mhz" || u == "ghz" {
        SensorCategory::Clock
    } else if l.contains("fan") && u.is_empty() {
        SensorCategory::Fan
    } else {
        SensorCategory::Other
    }
}

fn classify_hwinfo_type(t_reading: u32, unit: &str, label: &str) -> SensorCategory {
    match t_reading {
        1 => SensorCategory::Temperature,
        2 => SensorCategory::Voltage,
        3 => SensorCategory::Fan,
        5 => SensorCategory::Power,
        6 => SensorCategory::Clock,
        _ => classify_unit(unit, label),
    }
}

/// Parses an HWiNFO64 shared memory buffer (`HWiNFO_SENS_SM2`).
/// Safely uses `read_unaligned` and supports both 316-byte (`tReading`-prefixed) and 312-byte elements.
pub fn parse_hwinfo_sm2(buf: &[u8]) -> Option<Vec<ExternalSensorReading>> {
    let hdr_size = std::mem::size_of::<HwInfoSharedMem2>();
    if buf.len() < hdr_size {
        return None;
    }
    let hdr = unsafe { ptr::read_unaligned(buf.as_ptr() as *const HwInfoSharedMem2) };
    let sig = hdr.dw_signature;
    if sig != u32::from_ne_bytes(*b"HWiS") {
        return None;
    }

    let sensor_off = hdr.dw_offset_of_sensor_section as usize;
    let sensor_sz = hdr.dw_size_of_sensor_element as usize;
    let sensor_cnt = hdr.dw_num_sensor_elements as usize;
    let read_off = hdr.dw_offset_of_reading_section as usize;
    let read_sz = hdr.dw_size_of_reading_element as usize;
    let read_cnt = hdr.dw_num_reading_elements as usize;

    if sensor_cnt > 512 || read_cnt > 4096 || sensor_sz < 264 || read_sz < 312 {
        return None;
    }
    let sensors_end = sensor_off.checked_add(sensor_cnt.checked_mul(sensor_sz)?)?;
    let reads_end = read_off.checked_add(read_cnt.checked_mul(read_sz)?)?;
    if sensors_end > buf.len() || reads_end > buf.len() {
        return None;
    }

    let mut device_names = Vec::with_capacity(sensor_cnt);
    for i in 0..sensor_cnt {
        let p = unsafe { buf.as_ptr().add(sensor_off + i * sensor_sz) as *const HwInfoSensorElement };
        let se = unsafe { ptr::read_unaligned(p) };
        let user = cstr_bytes(&se.sz_sensor_name_user);
        let orig = cstr_bytes(&se.sz_sensor_name_orig);
        device_names.push(if !user.is_empty() { user } else { orig });
    }

    let mut out = Vec::with_capacity(read_cnt);
    let has_treading = read_sz >= std::mem::size_of::<HwInfoReadingElement316>();
    for i in 0..read_cnt {
        let base = unsafe { buf.as_ptr().add(read_off + i * read_sz) };
        let (sensor_idx, label, unit, val, min_v, max_v, cat) = if has_treading {
            let re = unsafe { ptr::read_unaligned(base as *const HwInfoReadingElement316) };
            let user = cstr_bytes(&re.sz_label_user);
            let orig = cstr_bytes(&re.sz_label_orig);
            let lbl = if !user.is_empty() { user } else { orig };
            let u = cstr_bytes(&re.sz_unit);
            let c = classify_hwinfo_type(re.t_reading, &u, &lbl);
            (re.dw_sensor_index as usize, lbl, u, re.value, re.value_min, re.value_max, c)
        } else {
            let re = unsafe { ptr::read_unaligned(base as *const HwInfoReadingElement312) };
            let user = cstr_bytes(&re.sz_label_user);
            let orig = cstr_bytes(&re.sz_label_orig);
            let lbl = if !user.is_empty() { user } else { orig };
            let u = cstr_bytes(&re.sz_unit);
            let c = classify_unit(&u, &lbl);
            (re.dw_sensor_index as usize, lbl, u, re.value, re.value_min, re.value_max, c)
        };
        if !val.is_finite() || label.is_empty() {
            continue;
        }
        let device = device_names
            .get(sensor_idx)
            .cloned()
            .unwrap_or_else(|| "System".to_string());
        out.push(ExternalSensorReading {
            source: "HWiNFO64".to_string(),
            device,
            label,
            category: cat,
            value: val,
            min: if min_v.is_finite() { min_v } else { val },
            max: if max_v.is_finite() { max_v } else { val },
            unit,
        });
    }
    Some(out)
}

/// Parses an AIDA64 shared memory XML string (`AIDA64_SensorValues`).
pub fn parse_aida64_xml(xml: &str) -> Vec<ExternalSensorReading> {
    let mut out = Vec::new();
    let tag_map = [
        ("temp", SensorCategory::Temperature, "°C"),
        ("fan", SensorCategory::Fan, "RPM"),
        ("volt", SensorCategory::Voltage, "V"),
        ("pwr", SensorCategory::Power, "W"),
    ];
    for (tag, cat, unit) in tag_map {
        let open = format!("<{}>", tag);
        let close = format!("</{}>", tag);
        let mut rest = xml;
        while let Some(s) = rest.find(&open) {
            let after = &rest[s + open.len()..];
            let Some(e) = after.find(&close) else { break; };
            let block = &after[..e];
            let label = extract_xml_tag(block, "label").unwrap_or_default();
            let val_opt = extract_xml_tag(block, "value").and_then(|v| v.trim().parse::<f64>().ok());
            if !label.is_empty() {
                if let Some(val) = val_opt {
                    if val.is_finite() {
                        out.push(ExternalSensorReading {
                            source: "AIDA64".to_string(),
                            device: "Motherboard".to_string(),
                            label,
                            category: cat,
                            value: val,
                            min: val,
                            max: val,
                            unit: unit.to_string(),
                        });
                    }
                }
            }
            rest = &after[e + close.len()..];
        }
    }
    out
}

fn extract_xml_tag(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{}>", tag);
    let close = format!("</{}>", tag);
    let s = block.find(&open)?;
    let after = &block[s + open.len()..];
    let e = after.find(&close)?;
    Some(after[..e].trim().to_string())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExtSource {
    None,
    HwInfoGlobal,
    HwInfoLocal,
    Aida64,
}

pub struct ExternalSensorReader {
    source: ExtSource,
    last_probe: Instant,
    nvme_allowed: Option<bool>,
}

impl ExternalSensorReader {
    pub fn new() -> Self {
        Self {
            source: ExtSource::None,
            last_probe: Instant::now() - Duration::from_secs(10),
            nvme_allowed: None,
        }
    }

    pub fn sample(&mut self) -> (Option<String>, Vec<ExternalSensorReading>) {
        if self.source == ExtSource::None {
            if self.last_probe.elapsed() < Duration::from_secs(5) {
                return (None, Vec::new());
            }
            self.last_probe = Instant::now();
            self.probe();
        }

        match self.source {
            ExtSource::None => (None, Vec::new()),
            ExtSource::HwInfoGlobal => match read_hwinfo_mapping(w!(r"Global\HWiNFO_SENS_SM2")) {
                Some(readings) => (Some("HWiNFO64 Shared Memory".to_string()), readings),
                None => {
                    self.source = ExtSource::None;
                    (None, Vec::new())
                }
            },
            ExtSource::HwInfoLocal => match read_hwinfo_mapping(w!(r"Local\HWiNFO_SENS_SM2")) {
                Some(readings) => (Some("HWiNFO64 Shared Memory".to_string()), readings),
                None => {
                    self.source = ExtSource::None;
                    (None, Vec::new())
                }
            },
            ExtSource::Aida64 => match read_aida64_mapping() {
                Some(readings) if !readings.is_empty() => {
                    (Some("AIDA64 Shared Memory".to_string()), readings)
                }
                _ => {
                    self.source = ExtSource::None;
                    (None, Vec::new())
                }
            },
        }
    }

    fn probe(&mut self) {
        if mapping_exists(w!(r"Global\HWiNFO_SENS_SM2")) {
            self.source = ExtSource::HwInfoGlobal;
        } else if mapping_exists(w!(r"Local\HWiNFO_SENS_SM2")) {
            self.source = ExtSource::HwInfoLocal;
        } else if mapping_exists(w!("AIDA64_SensorValues")) {
            self.source = ExtSource::Aida64;
        } else {
            self.source = ExtSource::None;
        }
    }

    /// Probes native NVMe/SSD temperature via `StorageDeviceTemperatureProperty` when elevated.
    /// Caches permission denial so non-admin runs pay zero per-tick overhead.
    pub fn try_read_nvme_temp_c(&mut self, disk_index: u32) -> Option<f32> {
        if self.nvme_allowed == Some(false) {
            return None;
        }
        unsafe {
            let path: Vec<u16> = format!(r"\\.\PhysicalDrive{}", disk_index)
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let h = match CreateFileW(
                windows::core::PCWSTR(path.as_ptr()),
                GENERIC_READ_ACCESS,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                Default::default(),
                HANDLE::default(),
            ) {
                Ok(h) => h,
                Err(_) => {
                    self.nvme_allowed = Some(false);
                    return None;
                }
            };
            let mut q = STORAGE_PROPERTY_QUERY {
                PropertyId: windows::Win32::System::Ioctl::STORAGE_PROPERTY_ID(STORAGE_DEVICE_TEMPERATURE_PROPERTY),
                QueryType: PropertyStandardQuery,
                ..Default::default()
            };
            let mut out = [0u8; 512];
            let mut ret: u32 = 0;
            let ok = DeviceIoControl(
                h,
                IOCTL_STORAGE_QUERY_PROPERTY,
                Some(&mut q as *mut _ as *const _),
                std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
                Some(out.as_mut_ptr() as *mut _),
                out.len() as u32,
                Some(&mut ret),
                None,
            )
            .is_ok();
            let _ = CloseHandle(h);
            if !ok || ret < 28 {
                if self.nvme_allowed.is_none() {
                    self.nvme_allowed = Some(false);
                }
                return None;
            }
            let cnt = u16::from_le_bytes([out[12], out[13]]);
            if cnt == 0 {
                return None;
            }
            let temp = i16::from_le_bytes([out[26], out[27]]);
            if temp > 0 && temp < 150 {
                self.nvme_allowed = Some(true);
                Some(temp as f32)
            } else {
                None
            }
        }
    }
}

fn mapping_exists(name: windows::core::PCWSTR) -> bool {
    unsafe {
        if let Ok(h) = OpenFileMappingW(FILE_MAP_READ.0, false, name) {
            let _ = CloseHandle(h);
            true
        } else {
            false
        }
    }
}

fn read_hwinfo_mapping(name: windows::core::PCWSTR) -> Option<Vec<ExternalSensorReading>> {
    unsafe {
        let h = OpenFileMappingW(FILE_MAP_READ.0, false, name).ok()?;
        let view = MapViewOfFile(h, FILE_MAP_READ, 0, 0, 0);
        if view.Value.is_null() {
            let _ = CloseHandle(h);
            return None;
        }
        // Query actual mapped size via VirtualQuery? Safe fixed check on header first.
        let hdr_len = std::mem::size_of::<HwInfoSharedMem2>();
        let hdr_slice = std::slice::from_raw_parts(view.Value as *const u8, hdr_len);
        let hdr = ptr::read_unaligned(hdr_slice.as_ptr() as *const HwInfoSharedMem2);
        let sig = hdr.dw_signature;
        let res = if sig == u32::from_ne_bytes(*b"HWiS") {
            let s_end = (hdr.dw_offset_of_sensor_section as usize)
                .checked_add((hdr.dw_num_sensor_elements as usize).checked_mul(hdr.dw_size_of_sensor_element as usize)?)?;
            let r_end = (hdr.dw_offset_of_reading_section as usize)
                .checked_add((hdr.dw_num_reading_elements as usize).checked_mul(hdr.dw_size_of_reading_element as usize)?)?;
            let total_len = s_end.max(r_end).min(4 * 1024 * 1024);
            let full = std::slice::from_raw_parts(view.Value as *const u8, total_len);
            parse_hwinfo_sm2(full)
        } else {
            None
        };
        let _ = UnmapViewOfFile(view);
        let _ = CloseHandle(h);
        res
    }
}

fn read_aida64_mapping() -> Option<Vec<ExternalSensorReading>> {
    unsafe {
        let h = OpenFileMappingW(FILE_MAP_READ.0, false, w!("AIDA64_SensorValues")).ok()?;
        let view = MapViewOfFile(h, FILE_MAP_READ, 0, 0, 0);
        if view.Value.is_null() {
            let _ = CloseHandle(h);
            return None;
        }
        let max_len = 65_536usize;
        let raw = std::slice::from_raw_parts(view.Value as *const u8, max_len);
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        let xml = String::from_utf8_lossy(&raw[..end]);
        let parsed = parse_aida64_xml(&xml);
        let _ = UnmapViewOfFile(view);
        let _ = CloseHandle(h);
        Some(parsed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_hwinfo_sm2_316() {
        let hdr_sz = std::mem::size_of::<HwInfoSharedMem2>();
        let se_sz = std::mem::size_of::<HwInfoSensorElement>();
        let re_sz = std::mem::size_of::<HwInfoReadingElement316>();
        let mut buf = vec![0u8; hdr_sz + se_sz + re_sz * 2];

        let hdr = HwInfoSharedMem2 {
            dw_signature: u32::from_ne_bytes(*b"HWiS"),
            dw_version: 1,
            dw_revision: 0,
            ull_polling_time: 1234,
            dw_offset_of_sensor_section: hdr_sz as u32,
            dw_size_of_sensor_element: se_sz as u32,
            dw_num_sensor_elements: 1,
            dw_offset_of_reading_section: (hdr_sz + se_sz) as u32,
            dw_size_of_reading_element: re_sz as u32,
            dw_num_reading_elements: 2,
        };
        unsafe {
            ptr::write_unaligned(buf.as_mut_ptr() as *mut HwInfoSharedMem2, hdr);

            let mut se = HwInfoSensorElement {
                dw_sensor_id: 1,
                dw_sensor_inst: 0,
                sz_sensor_name_orig: [0u8; 128],
                sz_sensor_name_user: [0u8; 128],
            };
            let dname = b"Nuvoton NCT6687D";
            se.sz_sensor_name_orig[..dname.len()].copy_from_slice(dname);
            ptr::write_unaligned(buf.as_mut_ptr().add(hdr_sz) as *mut HwInfoSensorElement, se);

            let mut r1 = HwInfoReadingElement316 {
                t_reading: 3, // Fan
                dw_sensor_index: 0,
                dw_reading_id: 1,
                sz_label_orig: [0u8; 128],
                sz_label_user: [0u8; 128],
                sz_unit: [0u8; 16],
                value: 1420.0,
                value_min: 900.0,
                value_max: 1850.0,
                value_avg: 1200.0,
            };
            r1.sz_label_orig[..7].copy_from_slice(b"CPU_FAN");
            r1.sz_unit[..3].copy_from_slice(b"RPM");
            ptr::write_unaligned(buf.as_mut_ptr().add(hdr_sz + se_sz) as *mut HwInfoReadingElement316, r1);

            let mut r2 = HwInfoReadingElement316 {
                t_reading: 1, // Temp
                dw_sensor_index: 0,
                dw_reading_id: 2,
                sz_label_orig: [0u8; 128],
                sz_label_user: [0u8; 128],
                sz_unit: [0u8; 16],
                value: 52.5,
                value_min: 34.0,
                value_max: 78.0,
                value_avg: 48.0,
            };
            r2.sz_label_orig[..3].copy_from_slice(b"VRM");
            r2.sz_unit[..1].copy_from_slice(b"C");
            ptr::write_unaligned(buf.as_mut_ptr().add(hdr_sz + se_sz + re_sz) as *mut HwInfoReadingElement316, r2);
        }

        let parsed = parse_hwinfo_sm2(&buf).expect("valid HWiNFO buffer");
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].device, "Nuvoton NCT6687D");
        assert_eq!(parsed[0].label, "CPU_FAN");
        assert_eq!(parsed[0].category, SensorCategory::Fan);
        assert_eq!(parsed[0].value, 1420.0);
        assert_eq!(parsed[1].label, "VRM");
        assert_eq!(parsed[1].category, SensorCategory::Temperature);
        assert_eq!(parsed[1].value, 52.5);
    }

    #[test]
    fn test_parse_aida64_xml() {
        let xml = "<temp><id>TCPU</id><label>CPU</label><value>49</value></temp><fan><id>FCPU</id><label>CPU Fan</label><value>1180</value></fan>";
        let parsed = parse_aida64_xml(xml);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].category, SensorCategory::Temperature);
        assert_eq!(parsed[0].value, 49.0);
        assert_eq!(parsed[1].category, SensorCategory::Fan);
        assert_eq!(parsed[1].value, 1180.0);
    }
}
