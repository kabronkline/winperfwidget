use crate::model::{
    CpuInventory, DiskInventory, FirmwareInventory, GpuInventory, HardwareInventory,
    MemoryInventory, MemoryModuleInfo, NetworkInventory, OsInventory, VolumeInfo,
};
use crate::telemetry::nvml::NvmlDeviceInfo;
use std::collections::BTreeMap;
use std::ffi::CStr;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_BUFFER_OVERFLOW, HANDLE};
#[cfg(feature = "ui")]
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
use windows::Win32::NetworkManagement::IpHelper::{
    GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
    GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    DISK_GEOMETRY_EX, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, IOCTL_STORAGE_GET_DEVICE_NUMBER,
    IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, StorageDeviceProperty,
    StorageDeviceSeekPenaltyProperty, DEVICE_SEEK_PENALTY_DESCRIPTOR, STORAGE_DEVICE_NUMBER,
    STORAGE_PROPERTY_QUERY, VOLUME_DISK_EXTENTS,
};

const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x0056_0000;
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_BINARY,
    REG_DWORD, REG_SZ,
};
use windows::Win32::System::SystemInformation::{
    EnumSystemFirmwareTables, GetLogicalProcessorInformationEx, GetSystemFirmwareTable,
    GetSystemInfo, GlobalMemoryStatusEx, RelationAll, RelationCache, RelationNumaNode,
    RelationProcessorCore, RelationProcessorPackage, FIRMWARE_TABLE_PROVIDER, MEMORYSTATUSEX,
    SYSTEM_INFO, SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};
use windows::Win32::System::Threading::{IsProcessorFeaturePresent, PF_VIRT_FIRMWARE_ENABLED};

pub fn collect_inventory(
    nvml_infos: &[NvmlDeviceInfo],
    d3dkmt_infos: &[GpuInventory],
) -> HardwareInventory {
    let (memory, firmware) = collect_memory_and_firmware();
    HardwareInventory {
        cpu: collect_cpu(),
        memory,
        disks: collect_disks(),
        network: collect_network(),
        gpus: collect_gpus(nvml_infos, d3dkmt_infos),
        os: collect_os(),
        firmware,
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn reg_read_string(root: HKEY, subkey: &str, value: &str) -> Option<String> {
    unsafe {
        let mut hkey = HKEY::default();
        let sk = wide(subkey);
        if RegOpenKeyExW(root, PCWSTR(sk.as_ptr()), 0, KEY_READ, &mut hkey).is_err() {
            return None;
        }
        let vn = wide(value);
        let mut ty = REG_SZ;
        let mut size: u32 = 0;
        let res = RegQueryValueExW(hkey, PCWSTR(vn.as_ptr()), None, Some(&mut ty), None, Some(&mut size));
        if res.is_err() || size == 0 {
            let _ = RegCloseKey(hkey);
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        let res2 = RegQueryValueExW(
            hkey,
            PCWSTR(vn.as_ptr()),
            None,
            Some(&mut ty),
            Some(buf.as_mut_ptr()),
            Some(&mut size),
        );
        let _ = RegCloseKey(hkey);
        if res2.is_err() {
            return None;
        }
        let u16_len = (size as usize) / 2;
        let wslice = std::slice::from_raw_parts(buf.as_ptr() as *const u16, u16_len);
        let end = wslice.iter().position(|&c| c == 0).unwrap_or(wslice.len());
        Some(String::from_utf16_lossy(&wslice[..end]).trim().to_string())
    }
}

pub fn reg_read_dword(root: HKEY, subkey: &str, value: &str) -> Option<u32> {
    unsafe {
        let mut hkey = HKEY::default();
        let sk = wide(subkey);
        if RegOpenKeyExW(root, PCWSTR(sk.as_ptr()), 0, KEY_READ, &mut hkey).is_err() {
            return None;
        }
        let vn = wide(value);
        let mut ty = REG_DWORD;
        let mut data: u32 = 0;
        let mut size: u32 = std::mem::size_of::<u32>() as u32;
        let res = RegQueryValueExW(
            hkey,
            PCWSTR(vn.as_ptr()),
            None,
            Some(&mut ty),
            Some(&mut data as *mut u32 as *mut u8),
            Some(&mut size),
        );
        let _ = RegCloseKey(hkey);
        if res.is_ok() { Some(data) } else { None }
    }
}

/// Reads the CPU brand string directly from silicon via x86_64 `cpuid` inline assembly
/// (`0x80000002..=0x80000004`), falling back cleanly to the Registry on non-x86_64 or empty output.
#[cfg(target_arch = "x86_64")]
fn cpuid_brand_string() -> Option<String> {
    unsafe fn cpuid_raw(leaf: u32) -> (u32, u32, u32, u32) {
        let (eax, ebx, ecx, edx): (u32, u32, u32, u32);
        // `rbx` is reserved by LLVM; save/restore it via a temp register.
        core::arch::asm!(
            "push rbx",
            "cpuid",
            "mov {ebx_out:e}, ebx",
            "pop rbx",
            inout("eax") leaf => eax,
            ebx_out = out(reg) ebx,
            lateout("ecx") ecx,
            lateout("edx") edx,
            options(nostack, preserves_flags),
        );
        (eax, ebx, ecx, edx)
    }
    unsafe {
        let max_ext = cpuid_raw(0x8000_0000).0;
        if max_ext < 0x8000_0004 {
            return None;
        }
        let mut raw = [0u8; 48];
        for (i, leaf) in [0x8000_0002u32, 0x8000_0003, 0x8000_0004].into_iter().enumerate() {
            let (a, b, c, d) = cpuid_raw(leaf);
            let off = i * 16;
            raw[off..off + 4].copy_from_slice(&a.to_le_bytes());
            raw[off + 4..off + 8].copy_from_slice(&b.to_le_bytes());
            raw[off + 8..off + 12].copy_from_slice(&c.to_le_bytes());
            raw[off + 12..off + 16].copy_from_slice(&d.to_le_bytes());
        }
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        let s = String::from_utf8_lossy(&raw[..end]).trim().to_string();
        (!s.is_empty()).then_some(s)
    }
}

#[cfg(not(target_arch = "x86_64"))]
fn cpuid_brand_string() -> Option<String> {
    None
}

fn collect_cpu() -> CpuInventory {
    let name = cpuid_brand_string()
        .or_else(|| {
            reg_read_string(
                HKEY_LOCAL_MACHINE,
                r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
                "ProcessorNameString",
            )
        })
        .unwrap_or_else(|| "Unknown Processor".to_string());
    let base_mhz = reg_read_dword(
        HKEY_LOCAL_MACHINE,
        r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
        "~MHz",
    )
    .unwrap_or(0);

    let mut sockets = 0u32;
    let mut cores = 0u32;
    let logical: u32;
    let mut l1_bytes = 0u64;
    let mut l2_bytes = 0u64;
    let mut l3_bytes = 0u64;

    unsafe {
        let mut sys = SYSTEM_INFO::default();
        GetSystemInfo(&mut sys);
        logical = sys.dwNumberOfProcessors;

        let mut len: u32 = 0;
        let _ = GetLogicalProcessorInformationEx(RelationAll, None, &mut len);
        if len > 0 {
            let mut buf = vec![0u8; len as usize];
            if GetLogicalProcessorInformationEx(
                RelationAll,
                Some(buf.as_mut_ptr() as *mut SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX),
                &mut len,
            )
            .is_ok()
            {
                let mut offset = 0usize;
                while offset + 8 <= len as usize {
                    let info = &*(buf.as_ptr().add(offset) as *const SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX);
                    if info.Size == 0 {
                        break;
                    }
                    if info.Relationship == RelationProcessorPackage {
                        sockets += 1;
                    } else if info.Relationship == RelationProcessorCore {
                        cores += 1;
                    } else if info.Relationship == RelationCache {
                        let cache = info.Anonymous.Cache;
                        match cache.Level {
                            1 => l1_bytes += cache.CacheSize as u64,
                            2 => l2_bytes += cache.CacheSize as u64,
                            3 => l3_bytes += cache.CacheSize as u64,
                            _ => {}
                        }
                    } else if info.Relationship == RelationNumaNode {
                        // ignore
                    }
                    offset += info.Size as usize;
                }
            }
        }

        let virt = IsProcessorFeaturePresent(PF_VIRT_FIRMWARE_ENABLED).as_bool();
        let arch = match sys.Anonymous.Anonymous.wProcessorArchitecture.0 {
            9 => "x64",
            12 => "ARM64",
            0 => "x86",
            _ => "Unknown",
        }
        .to_string();

        CpuInventory {
            name,
            base_speed_ghz: (base_mhz as f32) / 1000.0,
            sockets: sockets.max(1),
            cores: cores.max(1),
            logical_processors: logical.max(1),
            virtualization: virt,
            l1_cache_kb: (l1_bytes / 1024) as u32,
            l2_cache_kb: (l2_bytes / 1024) as u32,
            l3_cache_kb: (l3_bytes / 1024) as u32,
            architecture: arch,
        }
    }
}

pub fn reg_read_binary(root: HKEY, subkey: &str, value: &str) -> Option<Vec<u8>> {
    unsafe {
        let mut hkey = HKEY::default();
        let sk = wide(subkey);
        if RegOpenKeyExW(root, PCWSTR(sk.as_ptr()), 0, KEY_READ, &mut hkey).is_err() {
            return None;
        }
        let vn = wide(value);
        let mut ty = REG_BINARY;
        let mut size: u32 = 0;
        let res = RegQueryValueExW(hkey, PCWSTR(vn.as_ptr()), None, Some(&mut ty), None, Some(&mut size));
        if res.is_err() || size == 0 {
            let _ = RegCloseKey(hkey);
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        let res2 = RegQueryValueExW(
            hkey,
            PCWSTR(vn.as_ptr()),
            None,
            Some(&mut ty),
            Some(buf.as_mut_ptr()),
            Some(&mut size),
        );
        let _ = RegCloseKey(hkey);
        if res2.is_ok() {
            buf.truncate(size as usize);
            Some(buf)
        } else {
            None
        }
    }
}

fn collect_acpi_tables() -> Vec<String> {
    let mut tables = Vec::new();
    unsafe {
        const ACPI: u32 = 0x41435049;
        let provider = FIRMWARE_TABLE_PROVIDER(ACPI);
        let sz = EnumSystemFirmwareTables(provider, None);
        if sz >= 4 {
            let mut buf = vec![0u8; sz as usize];
            let got = EnumSystemFirmwareTables(provider, Some(&mut buf));
            for chunk in buf[..(got as usize).min(buf.len())].chunks_exact(4) {
                let name = String::from_utf8_lossy(chunk).trim().to_string();
                if !name.is_empty() && !tables.contains(&name) {
                    tables.push(name);
                }
            }
        }
    }
    tables.sort();
    tables
}

fn collect_memory_and_firmware() -> (MemoryInventory, FirmwareInventory) {
    let mut mem = MemoryInventory {
        form_factor: "DIMM".to_string(),
        ..Default::default()
    };
    let mut fw = FirmwareInventory {
        acpi_tables: collect_acpi_tables(),
        ..Default::default()
    };

    fw.secure_boot_enabled = reg_read_dword(
        HKEY_LOCAL_MACHINE,
        r"SYSTEM\CurrentControlSet\Control\SecureBoot\State",
        "UEFISecureBootEnabled",
    )
    .map(|v| v != 0);

    fw.uefi_post_time_ms = reg_read_dword(
        HKEY_LOCAL_MACHINE,
        r"SYSTEM\CurrentControlSet\Control\Session Manager\Power",
        "FwPOSTTime",
    )
    .filter(|&v| v > 0 && v < 300_000);

    unsafe {
        let mut ms = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if GlobalMemoryStatusEx(&mut ms).is_ok() {
            mem.total_bytes = ms.ullTotalPhys;
        }

        // Parse SMBIOS Types 0 (BIOS), 2 (Board), 4 (CPU Socket), 16/17 (Memory), and 43 (TPM).
        const RSMB: u32 = 0x52534D42;
        let provider = FIRMWARE_TABLE_PROVIDER(RSMB);
        let needed = GetSystemFirmwareTable(provider, 0, None);
        if needed > 8 {
            let mut buf = vec![0u8; needed as usize];
            let read = GetSystemFirmwareTable(provider, 0, Some(&mut buf));
            if read > 8 {
                let table_len = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]) as usize;
                let data = &buf[8..buf.len().min(8 + table_len)];
                let mut pos = 0usize;
                while pos + 4 <= data.len() {
                    let stype = data[pos];
                    let slen = data[pos + 1] as usize;
                    if slen < 4 || pos + slen > data.len() {
                        break;
                    }
                    let struct_bytes = &data[pos..pos + slen];
                    let mut str_pos = pos + slen;
                    let mut strings: Vec<String> = Vec::new();
                    while str_pos < data.len() {
                        if data[str_pos] == 0 {
                            str_pos += 1;
                            if strings.is_empty() && str_pos < data.len() && data[str_pos] == 0 {
                                str_pos += 1;
                            }
                            break;
                        }
                        let start = str_pos;
                        while str_pos < data.len() && data[str_pos] != 0 {
                            str_pos += 1;
                        }
                        let s = String::from_utf8_lossy(&data[start..str_pos]).trim().to_string();
                        strings.push(s);
                        if str_pos < data.len() {
                            str_pos += 1;
                        }
                    }

                    let get_str = |idx: u8| -> String {
                        if idx == 0 {
                            return String::new();
                        }
                        strings.get((idx - 1) as usize).cloned().unwrap_or_default()
                    };

                    if stype == 0 && slen >= 18 {
                        fw.bios_vendor = get_str(struct_bytes[4]);
                        fw.bios_version = get_str(struct_bytes[5]);
                        fw.bios_date = get_str(struct_bytes[8]);
                        if slen >= 20 {
                            // Characteristics Extension Byte 2, bit 3 == UEFI is supported
                            fw.uefi_supported = (struct_bytes[19] & 0x08) != 0 || fw.secure_boot_enabled.is_some();
                        }
                    } else if stype == 2 && slen >= 8 {
                        fw.board_manufacturer = get_str(struct_bytes[4]);
                        fw.board_product = get_str(struct_bytes[5]);
                        fw.board_version = get_str(struct_bytes[6]);
                    } else if stype == 4 && slen >= 20 {
                        fw.cpu_socket = get_str(struct_bytes[4]);
                        fw.cpu_ext_clock_mhz = u16::from_le_bytes([struct_bytes[18], struct_bytes[19]]) as u32;
                    } else if stype == 16 && slen >= 15 {
                        let devices = u16::from_le_bytes([struct_bytes[13], struct_bytes[14]]) as u32;
                        if devices > 0 && devices < 128 {
                            mem.slots_total += devices;
                        }
                    } else if stype == 17 && slen >= 21 {
                        let size_raw = u16::from_le_bytes([struct_bytes[12], struct_bytes[13]]);
                        let cap_bytes: u64 = if size_raw == 0 {
                            0
                        } else if size_raw == 0x7FFF && slen >= 32 {
                            let ext_mb = u32::from_le_bytes([
                                struct_bytes[28],
                                struct_bytes[29],
                                struct_bytes[30],
                                struct_bytes[31],
                            ]) & 0x7FFF_FFFF;
                            (ext_mb as u64) * 1024 * 1024
                        } else if (size_raw & 0x8000) != 0 {
                            ((size_raw & 0x7FFF) as u64) * 1024
                        } else {
                            (size_raw as u64) * 1024 * 1024
                        };

                        if cap_bytes > 0 {
                            let ff = struct_bytes[14];
                            mem.form_factor = match ff {
                                0x09 => "DIMM",
                                0x0D => "SODIMM",
                                0x0E => "SRIMM",
                                _ => "DIMM",
                            }
                            .to_string();

                            let mem_type = match struct_bytes[18] {
                                0x22 => "DDR5",
                                0x1A => "DDR4",
                                0x18 => "DDR3",
                                0x23 => "LPDDR5",
                                0x1E => "LPDDR4",
                                _ => "DRAM",
                            }
                            .to_string();

                            let mut speed = if slen >= 23 {
                                u16::from_le_bytes([struct_bytes[21], struct_bytes[22]]) as u32
                            } else {
                                0
                            };
                            if slen >= 34 {
                                let cfg_speed = u16::from_le_bytes([struct_bytes[32], struct_bytes[33]]) as u32;
                                if cfg_speed > 0 && cfg_speed < 20000 {
                                    speed = cfg_speed;
                                }
                            }
                            let locator = get_str(struct_bytes[16]);
                            let mfg = if slen >= 24 { get_str(struct_bytes[23]) } else { String::new() };
                            let part_number = if slen >= 27 { get_str(struct_bytes[26]) } else { String::new() };
                            let voltage_mv = if slen >= 40 {
                                u16::from_le_bytes([struct_bytes[38], struct_bytes[39]])
                            } else {
                                0
                            };

                            mem.slots_used += 1;
                            if speed > 0 && (mem.speed_mts == 0 || speed < mem.speed_mts) {
                                mem.speed_mts = speed;
                            }
                            mem.modules.push(MemoryModuleInfo {
                                capacity_bytes: cap_bytes,
                                speed_mts: speed,
                                locator,
                                manufacturer: mfg,
                                part_number,
                                voltage_mv,
                                memory_type: mem_type,
                            });
                        }
                    } else if stype == 43 && slen >= 16 {
                        fw.tpm_present = true;
                        let desc = get_str(struct_bytes[15]);
                        if !desc.is_empty() {
                            fw.tpm_description = desc;
                        } else {
                            let maj = struct_bytes[8];
                            let min = struct_bytes[9];
                            fw.tpm_description = format!("TPM {}.{}", maj, min);
                        }
                    }

                    pos = str_pos;
                }
            }
        }
    }

    if !fw.uefi_supported && (fw.secure_boot_enabled.is_some() || fw.uefi_post_time_ms.is_some()) {
        fw.uefi_supported = true;
    }
    if mem.slots_total < mem.slots_used {
        mem.slots_total = mem.slots_used;
    }
    (mem, fw)
}

#[repr(C)]
struct StorageDeviceDescriptorHeader {
    version: u32,
    size: u32,
    device_type: u8,
    device_type_modifier: u8,
    removable_media: u8,
    command_queueing: u8,
    vendor_id_offset: u32,
    product_id_offset: u32,
    product_revision_offset: u32,
    serial_number_offset: u32,
    bus_type: u32,
    raw_properties_length: u32,
}

fn cstr_at(buf: &[u8], offset: u32) -> String {
    let o = offset as usize;
    if o == 0 || o >= buf.len() {
        return String::new();
    }
    let slice = &buf[o..];
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).trim().to_string()
}

fn query_physical_drive(index: u32) -> Option<DiskInventory> {
    unsafe {
        let path = wide(&format!(r"\\.\PhysicalDrive{}", index));
        // Open with zero access mask so non-admin users can still read descriptor & geometry!
        let handle = CreateFileW(
            PCWSTR(path.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            Default::default(),
            HANDLE::default(),
        )
        .ok()?;

        let mut model = String::new();
        let mut bus_type = 0u32;

        // Product ID & Bus Type
        let mut q = STORAGE_PROPERTY_QUERY {
            PropertyId: StorageDeviceProperty,
            QueryType: PropertyStandardQuery,
            ..Default::default()
        };
        let mut out_buf = [0u8; 1024];
        let mut returned: u32 = 0;
        if DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(&mut q as *mut _ as *const _),
            std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some(out_buf.as_mut_ptr() as *mut _),
            out_buf.len() as u32,
            Some(&mut returned),
            None,
        )
        .is_ok()
            && returned as usize >= std::mem::size_of::<StorageDeviceDescriptorHeader>()
        {
            let hdr = &*(out_buf.as_ptr() as *const StorageDeviceDescriptorHeader);
            bus_type = hdr.bus_type;
            let vendor = cstr_at(&out_buf[..returned as usize], hdr.vendor_id_offset);
            let product = cstr_at(&out_buf[..returned as usize], hdr.product_id_offset);
            model = if !vendor.is_empty() && !product.starts_with(&vendor) {
                format!("{} {}", vendor, product)
            } else {
                product
            };
        }

        // Seek penalty -> SSD vs HDD
        let mut has_seek_penalty = true;
        let mut q_seek = STORAGE_PROPERTY_QUERY {
            PropertyId: StorageDeviceSeekPenaltyProperty,
            QueryType: PropertyStandardQuery,
            ..Default::default()
        };
        let mut seek_desc = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
        if DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(&mut q_seek as *mut _ as *const _),
            std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some(&mut seek_desc as *mut _ as *mut _),
            std::mem::size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32,
            Some(&mut returned),
            None,
        )
        .is_ok()
        {
            has_seek_penalty = seek_desc.IncursSeekPenalty.as_bool();
        }

        // Disk capacity
        let mut size_bytes = 0u64;
        let mut geom_buf = [0u8; 256];
        if DeviceIoControl(
            handle,
            IOCTL_DISK_GET_DRIVE_GEOMETRY_EX,
            None,
            0,
            Some(geom_buf.as_mut_ptr() as *mut _),
            geom_buf.len() as u32,
            Some(&mut returned),
            None,
        )
        .is_ok()
            && returned as usize >= std::mem::size_of::<DISK_GEOMETRY_EX>()
        {
            let geom = &*(geom_buf.as_ptr() as *const DISK_GEOMETRY_EX);
            size_bytes = geom.DiskSize.max(0) as u64;
        }

        let _ = CloseHandle(handle);

        let interface_type = match bus_type {
            17 => "NVMe",
            11 => "SATA",
            7 => "USB",
            8 => "RAID",
            3 => "ATA",
            1 => "SCSI",
            _ => "Storage",
        }
        .to_string();

        let media_type = if bus_type == 17 {
            "SSD (NVMe)".to_string()
        } else if !has_seek_penalty {
            format!("SSD ({})", interface_type)
        } else {
            format!("HDD ({})", interface_type)
        };

        if model.is_empty() {
            model = format!("Physical Disk {}", index);
        }

        Some(DiskInventory {
            index,
            model,
            interface_type,
            media_type,
            size_bytes,
            drive_letters: Vec::new(),
            volumes: Vec::new(),
        })
    }
}

/// Size and free bytes of a volume. `root` is its path, such as `C:\`, with a zero at the end.
fn volume_space(root: &[u16]) -> (u64, u64) {
    let (mut total, mut free) = (0, 0);
    unsafe {
        let _ = GetDiskFreeSpaceExW(PCWSTR(root.as_ptr()), None, Some(&mut total), Some(&mut free));
    }
    (total, free)
}

/// Reads the free space again, which changes while the rest of the inventory stays the same.
pub fn refresh_free_space(disks: &mut [DiskInventory]) {
    for volume in disks.iter_mut().flat_map(|d| &mut d.volumes) {
        (volume.total_bytes, volume.free_bytes) = volume_space(&wide(&format!(r"{}\", volume.letter)));
    }
}

fn collect_disks() -> Vec<DiskInventory> {
    let mut disks: BTreeMap<u32, DiskInventory> = BTreeMap::new();
    let mut unmapped_volumes: Vec<VolumeInfo> = Vec::new();

    for idx in 0..16u32 {
        if let Some(d) = query_physical_drive(idx) {
            disks.insert(idx, d);
        }
    }

    // Map logical drive letters (C:, E:, ...) to physical disk numbers.
    unsafe {
        let mask = GetLogicalDrives();
        for bit in 0..26u32 {
            if (mask & (1 << bit)) == 0 {
                continue;
            }
            let ch = (b'A' + bit as u8) as char;
            let root = format!("{}:\\", ch);
            let wroot = wide(&root);
            // DRIVE_FIXED == 3
            if GetDriveTypeW(PCWSTR(wroot.as_ptr())) != 3 {
                continue;
            }

            let (total, free_total) = volume_space(&wroot);

            let mut label_buf = [0u16; 128];
            let _ = GetVolumeInformationW(
                PCWSTR(wroot.as_ptr()),
                Some(&mut label_buf),
                None,
                None,
                None,
                None,
            );
            let end = label_buf.iter().position(|&c| c == 0).unwrap_or(0);
            let label = String::from_utf16_lossy(&label_buf[..end]).trim().to_string();
            let letter = format!("{}:", ch);
            let vol = VolumeInfo {
                letter: letter.clone(),
                label,
                total_bytes: total,
                free_bytes: free_total,
            };

            let mut mapped_idx: Option<u32> = None;
            let dev_path = wide(&format!(r"\\.\{}:", ch));
            if let Ok(h) = CreateFileW(
                PCWSTR(dev_path.as_ptr()),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                Default::default(),
                HANDLE::default(),
            ) {
                let mut dev_num = STORAGE_DEVICE_NUMBER::default();
                let mut returned = 0u32;
                if DeviceIoControl(
                    h,
                    IOCTL_STORAGE_GET_DEVICE_NUMBER,
                    None,
                    0,
                    Some(&mut dev_num as *mut _ as *mut _),
                    std::mem::size_of::<STORAGE_DEVICE_NUMBER>() as u32,
                    Some(&mut returned),
                    None,
                )
                .is_ok()
                {
                    mapped_idx = Some(dev_num.DeviceNumber);
                } else {
                    // Fallback for secondary GPT/dynamic volumes where GET_DEVICE_NUMBER fails.
                    let mut vde = VOLUME_DISK_EXTENTS::default();
                    let mut ret2 = 0u32;
                    if DeviceIoControl(
                        h,
                        IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
                        None,
                        0,
                        Some(&mut vde as *mut _ as *mut _),
                        std::mem::size_of::<VOLUME_DISK_EXTENTS>() as u32,
                        Some(&mut ret2),
                        None,
                    )
                    .is_ok()
                        && vde.NumberOfDiskExtents >= 1
                    {
                        mapped_idx = Some(vde.Extents[0].DiskNumber);
                    }
                }
                let _ = CloseHandle(h);
            }

            if let Some(idx) = mapped_idx {
                let entry = disks.entry(idx).or_insert_with(|| DiskInventory {
                    index: idx,
                    model: format!("Disk {}", idx),
                    interface_type: "Storage".to_string(),
                    media_type: "SSD".to_string(),
                    size_bytes: total,
                    drive_letters: Vec::new(),
                    volumes: Vec::new(),
                });
                entry.drive_letters.push(letter);
                entry.volumes.push(vol);
            } else {
                unmapped_volumes.push(vol);
            }
        }
    }

    // Heuristic fallback: if exactly one physical disk has no mapped drive letters yet
    // and fits an unmapped fixed volume, attach it so e.g. Disk 1 (E:) always displays cleanly.
    for vol in unmapped_volumes {
        let candidates: Vec<u32> = disks
            .iter()
            .filter(|(_, d)| d.drive_letters.is_empty() && d.size_bytes >= vol.total_bytes)
            .map(|(idx, _)| *idx)
            .collect();
        if candidates.len() == 1 {
            if let Some(entry) = disks.get_mut(&candidates[0]) {
                entry.drive_letters.push(vol.letter.clone());
                entry.volumes.push(vol);
            }
        }
    }

    disks.into_values().collect()
}

fn collect_gpus(nvml_infos: &[NvmlDeviceInfo], d3dkmt_infos: &[GpuInventory]) -> Vec<GpuInventory> {
    // Fast path 1: when NVML reports GPU(s), skip CreateDXGIFactory1 completely.
    if !nvml_infos.is_empty() {
        return nvml_infos
            .iter()
            .map(|n| GpuInventory {
                index: n.index,
                name: n.name.clone(),
                driver_version: n.driver_version.clone(),
                vram_total_bytes: n.vram_total_bytes,
                has_nvml: true,
                vendor: "NVIDIA".to_string(),
            })
            .collect();
    }

    // Fast path 2: when inbox D3DKMT reports GPU(s), skip CreateDXGIFactory1 so dxgi.dll,
    // d3d11.dll, and vendor UMDs never load into the resident daemon (~0 MB extra RAM!).
    if !d3dkmt_infos.is_empty() {
        return d3dkmt_infos.to_vec();
    }

    #[cfg(not(feature = "ui"))]
    {
        Vec::new()
    }

    #[cfg(feature = "ui")]
    {
        let mut gpus = Vec::new();
        unsafe {
            if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() {
                let mut idx = 0u32;
                while let Ok(adapter) = factory.EnumAdapters1(idx) {
                    if let Ok(desc) = adapter.GetDesc1() {
                        // Skip Microsoft Basic Render Driver (software flag == 2).
                        if (desc.Flags & 2) != 0 {
                            idx += 1;
                            continue;
                        }
                        let end = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
                        let name = String::from_utf16_lossy(&desc.Description[..end]).trim().to_string();
                        let vendor = match desc.VendorId {
                            0x10DE => "NVIDIA",
                            0x1002 => "AMD",
                            0x8086 => "Intel",
                            _ => "Other",
                        }
                        .to_string();
                        gpus.push(GpuInventory {
                            index: gpus.len() as u32,
                            name,
                            driver_version: String::new(),
                            vram_total_bytes: desc.DedicatedVideoMemory as u64,
                            has_nvml: false,
                            vendor,
                        });
                    }
                    idx += 1;
                }
            }
        }
        gpus
    }
}

fn collect_network() -> Vec<NetworkInventory> {
    let mut out = Vec::new();
    unsafe {
        let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        let mut size: u32 = 32 * 1024;
        let mut buf = vec![0u8; size as usize];
        let mut ret = GetAdaptersAddresses(
            AF_UNSPEC.0 as u32,
            flags,
            None,
            Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
            &mut size,
        );
        if ret == ERROR_BUFFER_OVERFLOW.0 {
            buf.resize(size as usize, 0);
            ret = GetAdaptersAddresses(
                AF_UNSPEC.0 as u32,
                flags,
                None,
                Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
                &mut size,
            );
        }
        if ret != 0 {
            return out;
        }

        let mut cur = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !cur.is_null() {
            let a = &*cur;
            // Skip loopback (24) and tunnel (131)
            if a.IfType != 24 && a.IfType != 131 {
                let id = if !a.AdapterName.0.is_null() {
                    CStr::from_ptr(a.AdapterName.0 as *const i8)
                        .to_string_lossy()
                        .to_string()
                } else {
                    format!("if-{}", a.Anonymous1.Anonymous.IfIndex)
                };
                let name = pwstr_to_string(a.FriendlyName);
                let description = pwstr_to_string(a.Description);
                let is_up = a.OperStatus.0 == 1; // IfOperStatusUp

                // Only include active adapters or primary physical Ethernet/Wi-Fi.
                let is_physical = a.IfType == 6 || a.IfType == 71;
                if is_up || is_physical {
                    let adapter_type = match a.IfType {
                        71 => "Wi-Fi",
                        6 => "Ethernet",
                        _ => "Other",
                    }
                    .to_string();

                    let mac = if a.PhysicalAddressLength >= 6 {
                        (0..6)
                            .map(|i| format!("{:02X}", a.PhysicalAddress[i]))
                            .collect::<Vec<_>>()
                            .join(":")
                    } else {
                        String::new()
                    };

                    let mut ipv4 = String::new();
                    let mut ipv6 = String::new();
                    let mut ua = a.FirstUnicastAddress;
                    while !ua.is_null() {
                        let u = &*ua;
                        let sa = u.Address.lpSockaddr;
                        if !sa.is_null() {
                            if (*sa).sa_family == AF_INET && ipv4.is_empty() {
                                let sin = &*(sa as *const SOCKADDR_IN);
                                let b = sin.sin_addr.S_un.S_un_b;
                                ipv4 = format!("{}.{}.{}.{}", b.s_b1, b.s_b2, b.s_b3, b.s_b4);
                            } else if (*sa).sa_family == AF_INET6 && ipv6.is_empty() {
                                let sin6 = &*(sa as *const SOCKADDR_IN6);
                                let bytes = sin6.sin6_addr.u.Byte;
                                let segs: Vec<String> = (0..8)
                                    .map(|i| {
                                        let v = u16::from_be_bytes([bytes[i * 2], bytes[i * 2 + 1]]);
                                        format!("{:x}", v)
                                    })
                                    .collect();
                                ipv6 = segs.join(":");
                            }
                        }
                        ua = u.Next;
                    }

                    // Skip virtual disconnected Wi-Fi Direct duplicates.
                    let is_wifi_direct = description.contains("Wi-Fi Direct")
                        || name.contains("Local Area Connection*");
                    if !is_wifi_direct && (is_up || !ipv4.is_empty() || description.contains("Ethernet") || description.contains("Wi-Fi")) {
                        let raw_speed = a.ReceiveLinkSpeed.max(a.TransmitLinkSpeed);
                        let link_speed_bps = if raw_speed == u64::MAX || !is_up {
                            0
                        } else {
                            raw_speed
                        };
                        out.push(NetworkInventory {
                            id,
                            name,
                            description,
                            adapter_type,
                            link_speed_bps,
                            ipv4,
                            ipv6,
                            mac,
                            is_up,
                        });
                    }
                }
            }
            cur = a.Next;
        }
    }
    // Sort active adapters first
    out.sort_by_key(|n| (!n.is_up, n.name.clone()));
    out
}

fn collect_os() -> OsInventory {
    let caption = reg_read_string(
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        "ProductName",
    )
    .unwrap_or_else(|| "Windows".to_string());
    let build = reg_read_string(
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        "CurrentBuildNumber",
    )
    .unwrap_or_default();
    let display_ver = reg_read_string(
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        "DisplayVersion",
    )
    .unwrap_or_default();

    let fixed_caption = if build.parse::<u32>().unwrap_or(0) >= 22000 {
        caption.replace("Windows 10", "Windows 11")
    } else {
        caption
    };

    let hostname = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".to_string());
    OsInventory {
        caption: fixed_caption,
        version: display_ver,
        build,
        hostname,
    }
}

unsafe fn pwstr_to_string(p: PWSTR) -> String {
    if p.0.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while *p.0.add(len) != 0 {
        len += 1;
        if len > 512 {
            break;
        }
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p.0, len))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_refresh_free_space() {
        let volume = |l: &str| VolumeInfo { letter: l.into(), free_bytes: 1, ..Default::default() };
        let system = std::env::var("SystemDrive").unwrap();
        let mut disks = [DiskInventory { volumes: vec![volume(&system), volume("?:")], ..Default::default() }];
        refresh_free_space(&mut disks);
        let [known, missing] = &disks[0].volumes[..] else { panic!() };
        assert!(known.total_bytes > known.free_bytes && known.free_bytes > 1, "{known:?}");
        assert_eq!((missing.total_bytes, missing.free_bytes), (0, 0));
    }
}
