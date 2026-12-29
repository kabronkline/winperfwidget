//! Values of the graphics cards that only a window shows, so the background process does not read them.
//!
//! NVIDIA's library NVML has most of them, but it takes 19 MB that a program never gets back, and 60 ms for each
//! reading. So a process of its own asks it once for the limits, and the rest comes from elsewhere.

use super::{nvapi, Loaded};
use crate::model::{GpuInventory, GpuSample, TelemetrySample};
use crate::telemetry::nvml::{NvmlLimits, NvmlReader};
use std::io::Write;
use windows::core::{GUID, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::{DEVPKEY_Device_DeviceDesc, DEVPROPKEY, DEVPROPTYPE};

pub const LIMITS_ARG: &str = "--nvidia-limits";

/// What the process that was started with `LIMITS_ARG` does.
pub fn print_limits() {
    let limits = NvmlReader::try_new().map(|r| r.limits()).unwrap_or_default();
    let _ = std::io::stdout().write_all(&serde_json::to_vec(&limits).unwrap_or_default());
}

fn ask_for_limits() -> Vec<NvmlLimits> {
    let has_nvml = std::env::var_os("SystemRoot").is_some_and(|dir| std::path::Path::new(&dir).join(r"System32\nvml.dll").exists());
    std::env::current_exe()
        .ok()
        .filter(|_| has_nvml)
        .and_then(|exe| std::process::Command::new(exe).arg(LIMITS_ARG).output().ok())
        .and_then(|output| serde_json::from_slice(&output.stdout).ok())
        .unwrap_or_default()
}

#[derive(Default)]
pub struct GpuExtras {
    limits: Loaded<Vec<NvmlLimits>>,
    /// The graphics cards that Windows knows, with their names.
    devices: Option<Vec<(String, u32)>>,
}

impl GpuExtras {
    pub fn start() -> Self {
        Self { limits: Loaded::start(ask_for_limits), devices: None }
    }

    /// Adds the limits, and with them the power in watts, as soon as they are known.
    pub fn add_limits(&mut self, cards: &mut [GpuInventory], sample: &mut TelemetrySample) {
        let Some(limits) = self.limits.get() else {
            return;
        };
        for (card, limit) in cards.iter_mut().filter(|c| c.has_nvml).zip(limits) {
            card.driver_version.clone_from(&limit.driver_version);
            if let Some(gpu) = sample.gpus.iter_mut().find(|g| g.index == card.index) {
                apply(limit, gpu);
            }
        }
    }

    /// Adds what only the pages about the graphics card show.
    pub fn add_details(&mut self, cards: &[GpuInventory], sample: &mut TelemetrySample) {
        let devices = self.devices.get_or_insert_with(graphics_cards);
        for (i, card) in cards.iter().enumerate() {
            // Two cards of the same kind have the same name.
            let nth = cards[..i].iter().filter(|c| c.name == card.name).count();
            let device = devices.iter().filter(|(name, _)| *name == card.name).nth(nth);
            let gpu = sample.gpus.iter_mut().find(|g| g.index == card.index && g.pcie_gen_cur.is_none());
            if let (Some(&(_, device)), Some(gpu)) = (device, gpu) {
                [gpu.pcie_gen_cur, gpu.pcie_width_cur, gpu.pcie_gen_max, gpu.pcie_width_max] = [9, 10, 11, 12].map(|id| pci_property(device, id));
            }
        }
        if !cards.iter().any(|c| c.has_nvml) {
            return;
        }
        for (card, load) in cards.iter().filter(|c| c.has_nvml).zip(nvapi::loads()) {
            // The background process sends the state if the user has turned on NVML for it.
            if let Some(gpu) = sample.gpus.iter_mut().find(|g| g.index == card.index && g.p_state.is_none()) {
                gpu.mem_ctrl_pct = load.memory_controller_pct.unwrap_or(0.0);
                gpu.pcie_pct = load.pcie_pct;
                gpu.p_state = load.state;
                gpu.throttle_reasons = load.slowed_by;
            }
        }
    }
}

fn apply(limit: &NvmlLimits, gpu: &mut GpuSample) {
    gpu.temp_slowdown_c = limit.temp_slowdown_c.or(gpu.temp_slowdown_c);
    gpu.temp_shutdown_c = limit.temp_shutdown_c.or(gpu.temp_shutdown_c);
    gpu.power_limit_w = gpu.power_limit_w.or(limit.power_limit_w);
    // Windows gives the power as a share of what the card is made for.
    if let (None, Some(pct), Some(full)) = (gpu.power_w, gpu.power_pct, limit.power_default_w) {
        gpu.power_w = Some(full * pct / 100.0);
    }
}

fn graphics_cards() -> Vec<(String, u32)> {
    let class: Vec<u16> = "{4d36e968-e325-11ce-bfc1-08002be10318}\0".encode_utf16().collect();
    let class = PCWSTR(class.as_ptr());
    let flags = CM_GETIDLIST_FILTER_CLASS | CM_GETIDLIST_FILTER_PRESENT;
    let mut len = 0;
    let mut ids = Vec::new();
    unsafe {
        if CM_Get_Device_ID_List_SizeW(&mut len, class, flags) == CR_SUCCESS {
            ids.resize(len as usize, 0u16);
            if CM_Get_Device_ID_ListW(class, &mut ids, flags) != CR_SUCCESS {
                ids.clear();
            }
        }
        ids.split_mut(|&c| c == 0)
            .filter(|id| !id.is_empty())
            .filter_map(|id| {
                let id: Vec<u16> = id.iter().copied().chain([0]).collect();
                let mut device = 0;
                if CM_Locate_DevNodeW(&mut device, PCWSTR(id.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS {
                    return None;
                }
                let mut name = [0u8; 512];
                let len = property(device, &DEVPKEY_Device_DeviceDesc, &mut name)?;
                let name: Vec<u16> = name[..len].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                Some((String::from_utf16_lossy(&name).trim_end_matches('\0').trim().to_string(), device))
            })
            .collect()
    }
}

/// Speed and width of the link to the card.
fn pci_property(device: u32, id: u32) -> Option<u32> {
    let key = DEVPROPKEY { fmtid: GUID::from_u128(0x3ab22e31_8264_4b4e_9af5_a8d2d8e33e62), pid: id };
    let mut value = [0u8; 4];
    (property(device, &key, &mut value) == Some(4)).then(|| u32::from_le_bytes(value))
}

fn property(device: u32, key: &DEVPROPKEY, value: &mut [u8]) -> Option<usize> {
    let mut kind = DEVPROPTYPE::default();
    let mut len = value.len() as u32;
    let result = unsafe { CM_Get_DevNode_PropertyW(device, key, &mut kind, Some(value.as_mut_ptr()), &mut len, 0) };
    (result == CR_SUCCESS).then_some(len as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(index: u32, has_nvml: bool) -> GpuInventory {
        GpuInventory { index, has_nvml, ..Default::default() }
    }

    fn with(limits: Vec<NvmlLimits>) -> GpuExtras {
        GpuExtras { limits: Loaded { value: Some(limits), pending: None }, devices: None }
    }

    #[test]
    fn test_limits_go_to_the_nvidia_card() {
        let limit = NvmlLimits { power_default_w: Some(360.0), power_limit_w: Some(380.0), temp_shutdown_c: Some(93.0), ..Default::default() };
        let mut cards = [card(0, false), card(1, true)];
        let gpu = |index| GpuSample { index, power_pct: Some(50.0), temp_slowdown_c: Some(88.0), ..Default::default() };
        let mut sample = TelemetrySample { gpus: vec![gpu(0), gpu(1)], ..Default::default() };
        let mut extras = with(vec![limit]);
        extras.add_limits(&mut cards, &mut sample);
        assert_eq!(sample.gpus[0].power_w, None);
        let nvidia = &sample.gpus[1];
        assert_eq!((nvidia.power_w, nvidia.power_limit_w), (Some(180.0), Some(380.0)));
        assert_eq!((nvidia.temp_slowdown_c, nvidia.temp_shutdown_c), (Some(88.0), Some(93.0)));
    }

    #[test]
    fn test_measured_power_is_kept() {
        let mut gpu = GpuSample { power_w: Some(200.0), power_pct: Some(50.0), ..Default::default() };
        apply(&NvmlLimits { power_default_w: Some(360.0), ..Default::default() }, &mut gpu);
        assert_eq!(gpu.power_w, Some(200.0));
    }

    #[test]
    fn test_details_without_a_known_card() {
        let mut sample = TelemetrySample { gpus: vec![GpuSample::default()], ..Default::default() };
        with(Vec::new()).add_details(&[card(0, false)], &mut sample);
        assert_eq!(sample.gpus[0].pcie_gen_cur, None);
    }
}
