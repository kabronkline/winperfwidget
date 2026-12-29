//! The TPM, the security chip of the PC: what it is, and which uses of it Windows has written down. It
//! answers these questions without administrator rights. How busy it is, and which program works with it at
//! the moment, Windows tells only administrators.

use std::ffi::c_void;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::System::EventLog::*;
use windows::Win32::System::TpmBaseServices::*;

#[derive(Default)]
pub struct TpmReport {
    /// Label and text of each line about the chip.
    pub chip: Vec<(&'static str, String)>,
    /// The uses in the last 30 days, the latest first.
    pub uses: Vec<TpmUse>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TpmUse {
    pub at_ms: u64,
    pub what: &'static str,
    pub program: String,
}

struct LogEvent {
    id: u16,
    at_ms: u64,
    value: String,
}

const PASSKEY_SIGN_IN: &str = "Passkey sign-in";
const PASSKEY_CREATED: &str = "Passkey created";
const HELLO_KEY_CREATED: &str = "Windows Hello key created";

pub fn read_tpm() -> TpmReport {
    let chip = read_chip();
    if chip.is_empty() {
        return TpmReport::default();
    }
    // Only the events and the values below are read: no accounts and no websites.
    let hello = read_events(
        w!("Microsoft-Windows-HelloForBusiness/Operational"),
        "(EventID=5001 or EventID=5225)",
        // Only keys in hardware: 2 and 1 are what Windows calls them in these two events.
        "and (EventData[Data[@Name='CredentialType']='2'] or EventData[Data[@Name='KeyProvider']='1'])",
    );
    let passkeys = read_events(
        w!("Microsoft-Windows-WebAuthN/Operational"),
        "(EventID=1000 or EventID=1003 or EventID=1021 or EventID=1024 or EventID=2106)",
        "and (System[EventID!=2106] or EventData[Data[@Name='Name']='ImageName'])",
    );
    let windows = read_events(
        w!("System"),
        "((Provider[@Name='Microsoft-Windows-TPM-WMI'] and (EventID=519 or EventID=1025)) \
         or (Provider[@Name='TPM'] and (EventID=12 or EventID=14 or EventID=15)))",
        "",
    );
    TpmReport { chip, uses: list_uses(&hello, &passkeys, &windows) }
}

fn list_uses(hello: &[LogEvent], passkeys: &[LogEvent], windows: &[LogEvent]) -> Vec<TpmUse> {
    let mut uses = Vec::new();
    // Windows names the program in an event of its own before the one that says that the key was used.
    let mut program = "";
    for event in passkeys {
        let what = match event.id {
            2106 => {
                program = event.value.rsplit('\\').next().unwrap_or_default();
                continue;
            }
            1021 => PASSKEY_CREATED,
            1024 => PASSKEY_SIGN_IN,
            _ => {
                program = "";
                continue;
            }
        };
        let program = if program.is_empty() { "Unknown" } else { program };
        uses.push(TpmUse { at_ms: event.at_ms, what, program: program.into() });
    }
    for event in hello {
        // A new passkey shows up here as well.
        let of_passkey = uses.iter().any(|u| u.what == PASSKEY_CREATED && u.at_ms.abs_diff(event.at_ms) < 5_000);
        let what = if event.id == 5001 { "Windows Hello sign-in" } else { HELLO_KEY_CREATED };
        if !(of_passkey && what == HELLO_KEY_CREATED) {
            uses.push(TpmUse { at_ms: event.at_ms, what, program: "Windows".into() });
        }
    }
    uses.extend(windows.iter().map(|event| TpmUse {
        at_ms: event.at_ms,
        what: match event.id {
            519 => "TPM cleared",
            1025 => "Startup check",
            _ => "Hardware error",
        },
        program: "Windows".into(),
    }));
    uses.sort_by_key(|u| std::cmp::Reverse(u.at_ms));
    uses
}

/// The events of the last 30 days, the oldest first. Empty if the log is off or cannot be read.
fn read_events(channel: PCWSTR, which: &str, and: &str) -> Vec<LogEvent> {
    let query = format!("*[System[{which} and TimeCreated[timediff(@SystemTime) <= 2592000000]] {and}]");
    let paths = [w!("Event/System/EventID"), w!("Event/System/TimeCreated/@SystemTime"), w!("Event/EventData/Data[@Name='Value']")];
    let mut events = Vec::new();
    unsafe {
        let Ok(context) = EvtCreateRenderContext(Some(&paths), EvtRenderContextValues.0) else {
            return events;
        };
        if let Ok(found) = EvtQuery(None, channel, &HSTRING::from(query), EvtQueryChannelPath.0 | EvtQueryForwardDirection.0) {
            let mut batch = [0isize; 32];
            let mut count = 0;
            while EvtNext(found, &mut batch, 2_000, 0, &mut count).is_ok() {
                for &handle in batch.iter().take(count as usize) {
                    let event = EVT_HANDLE(handle);
                    events.extend(render(context, event));
                    let _ = EvtClose(event);
                }
            }
            let _ = EvtClose(found);
        }
        let _ = EvtClose(context);
    }
    events
}

unsafe fn render(context: EVT_HANDLE, event: EVT_HANDLE) -> Option<LogEvent> {
    // The values come first, and the texts that they point to behind them.
    let size = std::mem::size_of::<EVT_VARIANT>();
    let mut values = vec![EVT_VARIANT::default(); 128];
    let (mut used, mut count) = (0, 0);
    let bytes = (values.len() * size) as u32;
    if EvtRender(context, event, EvtRenderEventValues.0, bytes, Some(values.as_mut_ptr() as *mut c_void), &mut used, &mut count).is_err() {
        values.resize((used as usize).div_ceil(size).max(1), EVT_VARIANT::default());
        let bytes = (values.len() * size) as u32;
        EvtRender(context, event, EvtRenderEventValues.0, bytes, Some(values.as_mut_ptr() as *mut c_void), &mut used, &mut count).ok()?;
    }
    let (id, at, value) = (values.first()?, values.get(1)?, values.get(2)?);
    if id.Type != EvtVarTypeUInt16.0 as u32 || at.Type != EvtVarTypeFileTime.0 as u32 {
        return None;
    }
    Some(LogEvent {
        id: id.Anonymous.UInt16Val,
        // From 100 ns since 1601 to ms since 1970
        at_ms: (at.Anonymous.FileTimeVal / 10_000).saturating_sub(11_644_473_600_000),
        value: if value.Type == EvtVarTypeString.0 as u32 { value.Anonymous.StringVal.to_string().unwrap_or_default() } else { String::new() },
    })
}

fn read_chip() -> Vec<(&'static str, String)> {
    let params = TBS_CONTEXT_PARAMS2 {
        version: TBS_CONTEXT_VERSION_TWO,
        // Only TPM 2.0
        Anonymous: TBS_CONTEXT_PARAMS2_0 { asUINT32: 1 << 2 },
    };
    unsafe {
        let mut context = std::ptr::null_mut();
        if Tbsi_Context_Create(&params as *const _ as *const TBS_CONTEXT_PARAMS, &mut context) != 0 {
            return Vec::new();
        }
        let fixed = read_properties(context, 0x100, 13);
        let current = read_properties(context, 0x200, 19);
        Tbsip_Context_Close(context);
        describe_chip(&fixed, &current)
    }
}

/// Asks the chip for its properties, which changes nothing in it (TPM2_GetCapability).
unsafe fn read_properties(context: *const c_void, first: u32, count: u32) -> Vec<(u32, u32)> {
    let mut command = vec![0x80, 0x01, 0, 0, 0, 22, 0, 0, 0x01, 0x7A, 0, 0, 0, 6];
    command.extend(first.to_be_bytes());
    command.extend(count.to_be_bytes());
    let mut answer = vec![0u8; 4096];
    let mut length = answer.len() as u32;
    if Tbsip_Submit_Command(context, TBS_COMMAND_LOCALITY_ZERO, TBS_COMMAND_PRIORITY_NORMAL, &command, answer.as_mut_ptr(), &mut length) != 0 {
        return Vec::new();
    }
    answer.truncate(length as usize);
    parse_properties(&answer)
}

fn parse_properties(answer: &[u8]) -> Vec<(u32, u32)> {
    let number = |b: &[u8]| b.iter().fold(0u32, |n, &x| n << 8 | x as u32);
    // Tag, length and result, then whether there is more, the kind of answer and the count
    let (Some([0, 0, 0, 0]), Some(count), Some(pairs)) = (answer.get(6..10), answer.get(15..19), answer.get(19..)) else {
        return Vec::new();
    };
    pairs.chunks_exact(8).take(number(count) as usize).map(|p| (number(&p[..4]), number(&p[4..]))).collect()
}

fn describe_chip(fixed: &[(u32, u32)], current: &[(u32, u32)]) -> Vec<(&'static str, String)> {
    let get = |list: &[(u32, u32)], id: u32| list.iter().find(|p| p.0 == id).map(|p| p.1);
    let letters = |n: u32| String::from_utf8_lossy(&n.to_be_bytes()).trim_matches(['\0', ' ']).to_string();
    let mut rows = Vec::new();
    if let (Some(family), Some(revision)) = (get(fixed, 0x100), get(fixed, 0x102)) {
        rows.push(("Version:", format!("TPM {}, revision {}.{:02}", letters(family), revision / 100, revision % 100)));
    }
    if let Some(maker) = get(fixed, 0x105) {
        let maker = letters(maker);
        rows.push((
            "Made by:",
            match maker.as_str() {
                "INTC" => "Intel".into(),
                "IFX" => "Infineon".into(),
                "STM" => "STMicroelectronics".into(),
                "NTC" => "Nuvoton".into(),
                "MSFT" => "Microsoft".into(),
                "QCOM" => "Qualcomm".into(),
                _ => maker,
            },
        ));
    }
    if let (Some(a), Some(b)) = (get(fixed, 0x10B), get(fixed, 0x10C)) {
        rows.push(("Firmware:", format!("{}.{}.{}.{}", a >> 16, a & 0xFFFF, b >> 16, b & 0xFFFF)));
    }
    if let Some(state) = get(current, 0x200) {
        let locked = state & (1 << 9) != 0;
        rows.push(("Status:", if locked { "Locked after too many wrong tries" } else { "Ready" }.into()));
    }
    if let (Some(failed), Some(allowed)) = (get(current, 0x20E), get(current, 0x20F)) {
        rows.push(("Wrong tries:", format!("{failed} (locks at {allowed})")));
    }
    if let (Some(kept), Some(free)) = (get(current, 0x208), get(current, 0x209)) {
        rows.push(("Permanent keys:", format!("{kept}, room for {free} more")));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(id: u16, at_s: u64, value: &str) -> LogEvent {
        LogEvent { id, at_ms: at_s * 1000, value: value.into() }
    }

    #[test]
    fn test_uses_name_the_program_of_each_passkey() {
        let passkeys = [
            event(1003, 10, ""),
            event(2106, 10, r"C:\Program Files\Browser\browser.exe"),
            event(1024, 15, ""),
            // Started but given up
            event(1003, 20, ""),
            event(2106, 20, "editor.exe"),
            // No name was written down: the one before must not be taken for it.
            event(1003, 30, ""),
            event(1024, 35, ""),
            event(1000, 40, ""),
            event(2106, 40, "browser.exe"),
            event(1021, 45, ""),
        ];
        let hello = [event(5225, 44, ""), event(5225, 90, ""), event(5001, 100, "")];
        let windows = [event(1025, 5, ""), event(14, 200, "")];
        let uses: Vec<_> = list_uses(&hello, &passkeys, &windows).into_iter().map(|u| (u.at_ms / 1000, u.what, u.program)).collect();
        assert_eq!(
            uses,
            [
                (200, "Hardware error", "Windows".to_string()),
                (100, "Windows Hello sign-in", "Windows".into()),
                (90, HELLO_KEY_CREATED, "Windows".into()),
                (45, PASSKEY_CREATED, "browser.exe".into()),
                (35, PASSKEY_SIGN_IN, "Unknown".into()),
                (15, PASSKEY_SIGN_IN, "browser.exe".into()),
                (5, "Startup check", "Windows".into()),
            ]
        );
    }

    #[test]
    fn test_parse_properties() {
        let mut answer = vec![0x80, 0x01, 0, 0, 0, 35, 0, 0, 0, 0, 0, 0, 0, 0, 6, 0, 0, 0, 2];
        answer.extend([0, 0, 1, 5, b'A', b'M', b'D', 0, 0, 0, 1, 2, 0, 0, 0, 159]);
        assert_eq!(parse_properties(&answer), [(0x105, 0x414D_4400), (0x102, 159)]);
        for end in 0..answer.len() {
            parse_properties(&answer[..end]);
        }
        answer[9] = 1;
        assert!(parse_properties(&answer).is_empty(), "an error of the chip");
    }

    #[test]
    fn test_describe_chip() {
        let fixed = [(0x100, 0x322E_3000), (0x102, 159), (0x105, 0x494E_5443), (0x10B, 0x0006_0021), (0x10C, 6)];
        let rows = describe_chip(&fixed, &[(0x200, 0x604), (0x208, 4), (0x209, 12), (0x20E, 32), (0x20F, 32)]);
        let expected = [
            ("Version:", "TPM 2.0, revision 1.59"),
            ("Made by:", "Intel"),
            ("Firmware:", "6.33.0.6"),
            ("Status:", "Locked after too many wrong tries"),
            ("Wrong tries:", "32 (locks at 32)"),
            ("Permanent keys:", "4, room for 12 more"),
        ];
        assert_eq!(rows.iter().map(|r| (r.0, r.1.as_str())).collect::<Vec<_>>(), expected);
        assert!(describe_chip(&[], &[]).is_empty());
    }
}
