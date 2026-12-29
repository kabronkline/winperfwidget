//! NVIDIA's small library. It takes 2.5 MB, so it is loaded only when a page shows something from it.

use std::ffi::c_void;
use std::sync::OnceLock;
use windows::core::{s, w};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

type Query = unsafe extern "C" fn(u32) -> *const c_void;
type Gpu = *mut c_void;

/// The library's function with this number, or `None` without an NVIDIA driver that has it.
pub fn function(id: u32) -> Option<*const c_void> {
    static QUERY: OnceLock<Option<Query>> = OnceLock::new();
    let query = QUERY.get_or_init(|| unsafe {
        let module = LoadLibraryExW(w!("nvapi64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let query: Query = std::mem::transmute(GetProcAddress(module, s!("nvapi_QueryInterface"))?);
        let initialize = query(0x0150_E828);
        if initialize.is_null() {
            return None;
        }
        let initialize: unsafe extern "C" fn() -> i32 = std::mem::transmute(initialize);
        (initialize() == 0).then_some(query)
    });
    let function = unsafe { (*query)?(id) };
    (!function.is_null()).then_some(function)
}

#[derive(Default)]
pub struct Load {
    pub memory_controller_pct: Option<f32>,
    pub pcie_pct: Option<f32>,
    pub state: Option<String>,
    pub slowed_by: Vec<String>,
}

/// One entry for each NVIDIA card.
pub fn loads() -> Vec<Load> {
    let Some(list) = function(0xE5AC_921F) else {
        return Vec::new();
    };
    let mut gpus: [Gpu; 64] = [std::ptr::null_mut(); 64];
    let mut count = 0;
    unsafe {
        let list: unsafe extern "C" fn(*mut Gpu, *mut u32) -> i32 = std::mem::transmute(list);
        if list(gpus.as_mut_ptr(), &mut count) != 0 {
            return Vec::new();
        }
        gpus.iter().take(count as usize).map(|&gpu| load(gpu)).collect()
    }
}

unsafe fn load(gpu: Gpu) -> Load {
    type Get = unsafe extern "C" fn(Gpu, *mut u32) -> i32;
    let get = |id: u32, value: &mut [u32]| match function(id) {
        Some(f) => std::mem::transmute::<*const c_void, Get>(f)(gpu, value.as_mut_ptr()) == 0,
        None => false,
    };
    let mut load = Load::default();
    // Version and flags, then a pair for each part of the card: whether it is there, and its load.
    let mut parts = [0u32; 18];
    parts[0] = std::mem::size_of_val(&parts) as u32 | 1 << 16;
    if get(0x60DE_D2ED, &mut parts) {
        let pct = |part: usize| (parts[2 + part * 2] & 1 == 1).then_some(parts[3 + part * 2] as f32);
        load.memory_controller_pct = pct(1);
        load.pcie_pct = pct(3);
    }
    let mut value = [0u32];
    if get(0x927D_A4F6, &mut value) {
        load.state = Some(format!("P{}", value[0]));
    }
    if get(0x7F7F_4600, &mut value) {
        load.slowed_by = reasons(value[0]);
    }
    load
}

fn reasons(bits: u32) -> Vec<String> {
    let all = [
        (0x01, "Temperature"),
        (0x02, "Power limit"),
        (0x04, "Running on battery"),
        (0x08, "Requested by a program"),
        (0x10, "Power supply too weak"),
    ];
    all.iter().filter(|(bit, _)| bits & bit != 0).map(|(_, name)| name.to_string()).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_reasons() {
        assert!(super::reasons(0).is_empty());
        assert_eq!(super::reasons(0x03), ["Temperature", "Power limit"]);
    }
}
