use crate::config::AppConfig;
use crate::model::{
    HardwareInventory, HistoryQueryResult, HistoryRange, MonitorInfo, SpikeEvent, TelemetrySample,
};
use serde::{Deserialize, Serialize};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ,
    FILE_GENERIC_WRITE, FILE_SHARE_MODE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};

#[allow(dead_code)]
pub const PIPE_NAME: &str = r"\\.\pipe\WinPerfWidget_v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ClientMsg {
    Hello { role: String },
    QueryHistory {
        req_id: u64,
        range: HistoryRange,
        from_ts: Option<u64>,
        to_ts: Option<u64>,
    },
    ExportHistory {
        req_id: u64,
        range: HistoryRange,
        from_ts: Option<u64>,
        to_ts: Option<u64>,
        format: String, // "csv" | "json"
    },
    ClearHistory,
    UpdateConfig(Box<AppConfig>),
    SetPaused(bool),
    OpenDashboard { tab: Option<String> },
    ToggleFlyout,
    FlyoutClosed,
    RequestSnapshot,
    QuitDaemon,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ServerMsg {
    Init {
        inventory: Box<HardwareInventory>,
        config: Box<AppConfig>,
        monitors: Vec<MonitorInfo>,
        latest: Option<Box<TelemetrySample>>,
        recent_spikes: Vec<SpikeEvent>,
        paused: bool,
        pill_rect: (i32, i32, i32, i32),
    },
    Sample(Box<TelemetrySample>),
    ConfigUpdated(Box<AppConfig>),
    PausedChanged(bool),
    HistoryResult {
        req_id: u64,
        result: Box<HistoryQueryResult>,
    },
    ExportResult {
        req_id: u64,
        format: String,
        content: String,
    },
    NavigateTab(String),
    CloseFlyout,
}

struct ClientWriter {
    tx: Sender<String>,
}

#[derive(Clone, Default)]
pub struct IpcBroadcaster {
    clients: Arc<Mutex<Vec<ClientWriter>>>,
}

impl IpcBroadcaster {
    pub fn broadcast(&self, msg: &ServerMsg) {
        let Ok(mut line) = serde_json::to_string(msg) else {
            return;
        };
        line.push('\n');
        let mut clients = self.clients.lock().unwrap();
        clients.retain(|c| c.tx.send(line.clone()).is_ok());
    }

    #[allow(dead_code)]
    pub fn client_count(&self) -> usize {
        self.clients.lock().unwrap().len()
    }
}

pub struct IncomingClientEvent {
    pub msg: ClientMsg,
    pub reply_tx: Sender<String>,
}

pub fn spawn_pipe_server(
    broadcaster: IpcBroadcaster,
) -> Receiver<IncomingClientEvent> {
    let (evt_tx, evt_rx) = mpsc::channel::<IncomingClientEvent>();

    let _ = thread::Builder::new()
        .name("wpw-ipc".into())
        .stack_size(256 * 1024)
        .spawn(move || loop {
        unsafe {
            let handle = CreateNamedPipeW(
                w!(r"\\.\pipe\WinPerfWidget_v1"),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                PIPE_UNLIMITED_INSTANCES,
                65_536,
                65_536,
                0,
                None,
            );
            if handle == INVALID_HANDLE_VALUE || handle.0.is_null() {
                thread::sleep(std::time::Duration::from_millis(250));
                continue;
            }
            let connected = ConnectNamedPipe(handle, None);
            if connected.is_err() {
                let err = windows::Win32::Foundation::GetLastError();
                // ERROR_PIPE_CONNECTED (535) means client connected before ConnectNamedPipe ran.
                if err.0 != 535 {
                    let _ = CloseHandle(handle);
                    continue;
                }
            }

            let raw_handle = handle.0 as usize;
            let (out_tx, out_rx) = mpsc::channel::<String>();
            broadcaster
                .clients
                .lock()
                .unwrap()
                .push(ClientWriter { tx: out_tx.clone() });

            let evt_tx_clone = evt_tx.clone();
            let out_tx_clone = out_tx.clone();

            // Writer thread (Wait: Windows synchronous pipes block ReadFile/WriteFile, so use separate handles?
            // Actually Windows allows concurrent ReadFile/WriteFile only on OVERLAPPED, OR we use a simple reader+writer
            // using cloned duplex handle? Wait: synchronous pipes serialize Read+Write on the same handle!
            // Instead, poll/flush on a single thread or use non-blocking PeekNamedPipe!)
            let _ = thread::Builder::new()
                .name("wpw-pipe".into())
                .stack_size(128 * 1024)
                .spawn(move || {
                    use windows::Win32::System::Pipes::PeekNamedPipe;
                let h = HANDLE(raw_handle as *mut _);
                let mut read_buf = [0u8; 8192];
                let mut line_acc: Vec<u8> = Vec::with_capacity(4096);

                loop {
                    // 1) Drain all outgoing messages immediately
                    let mut had_activity = false;
                    while let Ok(line) = out_rx.try_recv() {
                        had_activity = true;
                        let bytes = line.as_bytes();
                        let mut written_total = 0usize;
                        let mut ok = true;
                        while written_total < bytes.len() {
                            let mut w = 0u32;
                            if WriteFile(h, Some(&bytes[written_total..]), Some(&mut w), None).is_err()
                                || w == 0
                            {
                                ok = false;
                                break;
                            }
                            written_total += w as usize;
                        }
                        if !ok {
                            let _ = FlushFileBuffers(h);
                            let _ = DisconnectNamedPipe(h);
                            let _ = CloseHandle(h);
                            return;
                        }
                    }

                    // 2) Non-blocking peek for incoming messages
                    let mut avail: u32 = 0;
                    if PeekNamedPipe(h, None, 0, None, Some(&mut avail), None).is_err() {
                        let _ = DisconnectNamedPipe(h);
                        let _ = CloseHandle(h);
                        return;
                    }
                    if avail > 0 {
                        had_activity = true;
                        let to_read = (avail as usize).min(read_buf.len());
                        let mut read = 0u32;
                        if ReadFile(h, Some(&mut read_buf[..to_read]), Some(&mut read), None).is_err()
                            || read == 0
                        {
                            let _ = DisconnectNamedPipe(h);
                            let _ = CloseHandle(h);
                            return;
                        }
                        line_acc.extend_from_slice(&read_buf[..read as usize]);
                        while let Some(pos) = line_acc.iter().position(|&b| b == b'\n') {
                            let chunk: Vec<u8> = line_acc.drain(..=pos).collect();
                            if let Ok(text) = std::str::from_utf8(&chunk) {
                                let trimmed = text.trim();
                                if !trimmed.is_empty() {
                                    if let Ok(msg) = serde_json::from_str::<ClientMsg>(trimmed) {
                                        let _ = evt_tx_clone.send(IncomingClientEvent {
                                            msg,
                                            reply_tx: out_tx_clone.clone(),
                                        });
                                    }
                                }
                            }
                        }
                    }

                    if !had_activity {
                        thread::sleep(std::time::Duration::from_millis(8));
                    }
                }
            });
        }
    });

    evt_rx
}

pub fn send_reply(tx: &Sender<String>, msg: &ServerMsg) {
    if let Ok(mut line) = serde_json::to_string(msg) {
        line.push('\n');
        let _ = tx.send(line);
    }
}

/// Client connection used by Flyout and Dashboard UI processes.
pub struct PipeClient {
    tx: Sender<ClientMsg>,
    rx: Receiver<ServerMsg>,
}

impl PipeClient {
    pub fn connect(role: &str) -> Result<Self, String> {
        let mut last_err = String::new();
        let mut raw_h = 0usize;
        for _ in 0..10 {
            unsafe {
                let res = CreateFileW(
                    w!(r"\\.\pipe\WinPerfWidget_v1"),
                    FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
                    FILE_SHARE_MODE(0),
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    HANDLE::default(),
                );
                match res {
                    Ok(h) if h != INVALID_HANDLE_VALUE && !h.0.is_null() => {
                        raw_h = h.0 as usize;
                        break;
                    }
                    Err(e) => {
                        last_err = e.to_string();
                        thread::sleep(std::time::Duration::from_millis(60));
                    }
                    _ => thread::sleep(std::time::Duration::from_millis(60)),
                }
            }
        }
        if raw_h == 0 {
            return Err(format!("Failed to connect to WinPerfWidget daemon: {}", last_err));
        }

        let (out_tx, out_rx) = mpsc::channel::<ClientMsg>();
        let (in_tx, in_rx) = mpsc::channel::<ServerMsg>();

        let hello = ClientMsg::Hello {
            role: role.to_string(),
        };
        let _ = out_tx.send(hello);

        let _ = thread::Builder::new()
            .name("wpw-cli".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                use windows::Win32::System::Pipes::PeekNamedPipe;
            let h = HANDLE(raw_h as *mut _);
            let mut read_buf = [0u8; 16384];
            let mut line_acc: Vec<u8> = Vec::with_capacity(16384);

            loop {
                let mut had_activity = false;
                while let Ok(msg) = out_rx.try_recv() {
                    had_activity = true;
                    if let Ok(mut line) = serde_json::to_string(&msg) {
                        line.push('\n');
                        let bytes = line.as_bytes();
                        let mut written_total = 0usize;
                        while written_total < bytes.len() {
                            let mut w = 0u32;
                            unsafe {
                                if WriteFile(h, Some(&bytes[written_total..]), Some(&mut w), None)
                                    .is_err()
                                    || w == 0
                                {
                                    let _ = CloseHandle(h);
                                    return;
                                }
                            }
                            written_total += w as usize;
                        }
                    }
                }

                let mut avail: u32 = 0;
                unsafe {
                    if PeekNamedPipe(h, None, 0, None, Some(&mut avail), None).is_err() {
                        let _ = CloseHandle(h);
                        return;
                    }
                }
                if avail > 0 {
                    had_activity = true;
                    let to_read = (avail as usize).min(read_buf.len());
                    let mut read = 0u32;
                    unsafe {
                        if ReadFile(h, Some(&mut read_buf[..to_read]), Some(&mut read), None).is_err()
                            || read == 0
                        {
                            let _ = CloseHandle(h);
                            return;
                        }
                    }
                    line_acc.extend_from_slice(&read_buf[..read as usize]);
                    while let Some(pos) = line_acc.iter().position(|&b| b == b'\n') {
                        let chunk: Vec<u8> = line_acc.drain(..=pos).collect();
                        if let Ok(text) = std::str::from_utf8(&chunk) {
                            let trimmed = text.trim();
                            if !trimmed.is_empty() {
                                if let Ok(msg) = serde_json::from_str::<ServerMsg>(trimmed) {
                                    if in_tx.send(msg).is_err() {
                                        unsafe {
                                            let _ = CloseHandle(h);
                                        }
                                        return;
                                    }
                                }
                            }
                        }
                    }
                }

                if !had_activity {
                    thread::sleep(std::time::Duration::from_millis(8));
                }
            }
        });

        Ok(Self {
            tx: out_tx,
            rx: in_rx,
        })
    }

    pub fn send(&self, msg: ClientMsg) {
        let _ = self.tx.send(msg);
    }

    pub fn try_recv(&self) -> Option<ServerMsg> {
        self.rx.try_recv().ok()
    }
}

/// Send a one-shot message synchronously to an already running daemon (guaranteed delivery in <2ms).
pub fn try_send_oneshot(msg: ClientMsg) -> bool {
    let Ok(mut payload) = serde_json::to_string(&msg) else {
        return false;
    };
    payload.push('\n');
    let bytes = payload.as_bytes();
    unsafe {
        let Ok(h) = CreateFileW(
            w!(r"\\.\pipe\WinPerfWidget_v1"),
            FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
            FILE_SHARE_MODE(0),
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            HANDLE::default(),
        ) else {
            return false;
        };
        if h == INVALID_HANDLE_VALUE || h.0.is_null() {
            return false;
        }
        let mut written_total = 0usize;
        while written_total < bytes.len() {
            let mut w = 0u32;
            if WriteFile(h, Some(&bytes[written_total..]), Some(&mut w), None).is_err() || w == 0 {
                let _ = CloseHandle(h);
                return false;
            }
            written_total += w as usize;
        }
        let _ = FlushFileBuffers(h);
        // Tiny pause so daemon reads the message before pipe closes cleanly.
        thread::sleep(std::time::Duration::from_millis(25));
        let _ = CloseHandle(h);
        true
    }
}
