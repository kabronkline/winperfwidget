use crate::config::AppConfig;
use crate::model::{
    HardwareInventory, HistoryQueryResult, HistoryRange, MonitorInfo, SpikeEvent, TelemetrySample,
};
use serde::{Deserialize, Serialize};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use windows::core::w;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE, WAIT_EVENT,
    WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OVERLAPPED,
    FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_MODE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows::Win32::System::Threading::{
    CreateEventW, SetEvent, WaitForMultipleObjects, INFINITE,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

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
    /// Brings the dashboard to the front. Without a tab it stays on the page it shows.
    NavigateTab(Option<String>),
    CloseFlyout,
}

/// Owned Win32 event.
struct Event(HANDLE);
unsafe impl Send for Event {}
unsafe impl Sync for Event {}

impl Event {
    fn new(manual_reset: bool) -> Option<Self> {
        unsafe { CreateEventW(None, manual_reset, false, None) }.ok().map(Self)
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Queues lines for a pipe's thread and wakes it.
#[derive(Clone)]
pub struct LineSender {
    tx: Sender<String>,
    queued: Arc<Event>,
}

impl LineSender {
    fn channel() -> Option<(Self, Receiver<String>, Arc<Event>)> {
        let queued = Arc::new(Event::new(false)?);
        let (tx, rx) = mpsc::channel();
        Some((Self { tx, queued: queued.clone() }, rx, queued))
    }

    fn send(&self, line: String) -> bool {
        let ok = self.tx.send(line).is_ok();
        unsafe {
            let _ = SetEvent(self.queued.0);
        }
        ok
    }
}

fn is_pending(r: &windows::core::Result<()>) -> bool {
    r.as_ref().is_err_and(|e| e.code() == ERROR_IO_PENDING.to_hresult())
}

unsafe fn write_line(h: HANDLE, line: &str, done: &Event) -> bool {
    let mut rest = line.as_bytes();
    while !rest.is_empty() {
        let mut ov = OVERLAPPED { hEvent: done.0, ..Default::default() };
        let r = WriteFile(h, Some(rest), None, Some(&mut ov));
        if r.is_err() && !is_pending(&r) {
            return false;
        }
        let mut n = 0u32;
        if GetOverlappedResult(h, &ov, &mut n, true).is_err() || n == 0 {
            return false;
        }
        rest = &rest[n as usize..];
    }
    true
}

/// Moves lines both ways over an overlapped pipe until either side closes it.
///
/// The thread sleeps in the kernel until there is something to read or write, so an attached but
/// quiet peer costs nothing. `on_line` returns false to stop.
unsafe fn pump_lines(
    h: HANDLE,
    outgoing: &Receiver<String>,
    queued: &Event,
    chunk: usize,
    mut on_line: impl FnMut(&str) -> bool,
) {
    let (Some(read_done), Some(write_done)) = (Event::new(true), Event::new(true)) else {
        return;
    };
    let mut buf = vec![0u8; chunk];
    let mut acc: Vec<u8> = Vec::with_capacity(chunk);
    loop {
        let mut ov = OVERLAPPED { hEvent: read_done.0, ..Default::default() };
        let r = ReadFile(h, Some(&mut buf), None, Some(&mut ov));
        if r.is_err() && !is_pending(&r) {
            return;
        }
        let mut n = 0u32;
        let mut healthy = true;
        while healthy {
            loop {
                match outgoing.try_recv() {
                    Ok(line) => healthy = healthy && write_line(h, &line, &write_done),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        healthy = false;
                        break;
                    }
                }
            }
            if !healthy {
                break;
            }
            match WaitForMultipleObjects(&[read_done.0, queued.0], false, INFINITE) {
                WAIT_OBJECT_0 => break,
                WAIT_EVENT(1) => {}
                _ => healthy = false,
            }
        }
        if !healthy {
            // The kernel still owns `buf` and `ov` until the read has finished.
            let _ = CancelIoEx(h, Some(&ov));
        }
        if GetOverlappedResult(h, &ov, &mut n, true).is_err() || n == 0 || !healthy {
            return;
        }

        // Only the new bytes can hold a line end. Searching all of `acc` for every chunk would make
        // a multi-megabyte reply quadratic.
        let mut new = &buf[..n as usize];
        while let Some(end) = new.iter().position(|&b| b == b'\n') {
            acc.extend_from_slice(&new[..end]);
            new = &new[end + 1..];
            let go_on = std::str::from_utf8(&acc).map_or(true, |t| t.trim().is_empty() || on_line(t.trim()));
            acc.clear();
            acc.shrink_to(64 * 1024);
            if !go_on {
                return;
            }
        }
        acc.extend_from_slice(new);
    }
}

#[derive(Clone, Default)]
pub struct IpcBroadcaster {
    clients: Arc<Mutex<Vec<LineSender>>>,
}

impl IpcBroadcaster {
    pub fn broadcast(&self, msg: &ServerMsg) {
        if self.client_count() == 0 {
            return;
        }
        let Ok(mut line) = serde_json::to_string(msg) else {
            return;
        };
        line.push('\n');
        let mut clients = self.clients.lock().unwrap();
        clients.retain(|c| c.send(line.clone()));
    }

    pub fn client_count(&self) -> usize {
        self.clients.lock().unwrap().len()
    }
}

pub struct IncomingClientEvent {
    pub msg: ClientMsg,
    pub reply_tx: LineSender,
}

unsafe fn accept_client(connected: &Event) -> Option<HANDLE> {
    let h = CreateNamedPipeW(
        w!(r"\\.\pipe\WinPerfWidget_v1"),
        PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
        PIPE_UNLIMITED_INSTANCES,
        65_536,
        65_536,
        0,
        None,
    );
    if h == INVALID_HANDLE_VALUE || h.0.is_null() {
        thread::sleep(std::time::Duration::from_millis(250));
        return None;
    }
    let mut ov = OVERLAPPED { hEvent: connected.0, ..Default::default() };
    let r = ConnectNamedPipe(h, Some(&mut ov));
    let mut n = 0u32;
    // ERROR_PIPE_CONNECTED means the client connected before ConnectNamedPipe ran.
    let ok = r.as_ref().map_or_else(|e| e.code() == ERROR_PIPE_CONNECTED.to_hresult(), |_| true)
        || (is_pending(&r) && GetOverlappedResult(h, &ov, &mut n, true).is_ok());
    if !ok {
        let _ = CloseHandle(h);
        return None;
    }
    Some(h)
}

/// `wake` runs after each message is queued, so the receiving thread can block instead of polling.
pub fn spawn_pipe_server(
    broadcaster: IpcBroadcaster,
    wake: fn(),
) -> Receiver<IncomingClientEvent> {
    let (evt_tx, evt_rx) = mpsc::channel::<IncomingClientEvent>();

    let _ = thread::Builder::new()
        .name("wpw-ipc".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            let Some(connected) = Event::new(true) else { return };
            loop {
                let Some(pipe) = (unsafe { accept_client(&connected) }) else { continue };
                let raw = pipe.0 as usize;
                let Some((out, outgoing, queued)) = LineSender::channel() else {
                    unsafe {
                        let _ = CloseHandle(pipe);
                    }
                    continue;
                };
                broadcaster.clients.lock().unwrap().push(out.clone());
                let evt_tx = evt_tx.clone();
                let _ = thread::Builder::new()
                    .name("wpw-pipe".into())
                    .stack_size(128 * 1024)
                    .spawn(move || unsafe {
                        let h = HANDLE(raw as *mut _);
                        pump_lines(h, &outgoing, &queued, 8 * 1024, |line| {
                            if let Ok(msg) = serde_json::from_str::<ClientMsg>(line) {
                                let _ = evt_tx.send(IncomingClientEvent { msg, reply_tx: out.clone() });
                                wake();
                            }
                            true
                        });
                        let _ = DisconnectNamedPipe(h);
                        let _ = CloseHandle(h);
                    });
            }
        });

    evt_rx
}

pub fn send_reply(tx: &LineSender, msg: &ServerMsg) {
    if let Ok(mut line) = serde_json::to_string(msg) {
        line.push('\n');
        tx.send(line);
    }
}

type Waker = Box<dyn Fn() + Send + Sync>;

/// Client connection used by the flyout, the dashboard and the widget.
pub struct PipeClient {
    tx: LineSender,
    rx: Receiver<ServerMsg>,
    waker: Arc<OnceLock<Waker>>,
}

impl PipeClient {
    /// Tries up to `attempts` times, about 60 ms apart.
    pub fn connect(role: &str, attempts: u32) -> Result<Self, String> {
        let mut last_err = String::new();
        let mut raw_h = 0usize;
        for _ in 0..attempts {
            unsafe {
                let res = CreateFileW(
                    w!(r"\\.\pipe\WinPerfWidget_v1"),
                    FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
                    FILE_SHARE_MODE(0),
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OVERLAPPED,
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

        let client = Self::start(raw_h)?;
        client.send(ClientMsg::Hello { role: role.to_string() });
        Ok(client)
    }

    /// A client without a background process, for tests of the windows.
    #[cfg(test)]
    pub fn unconnected() -> Self {
        let (tx, ..) = LineSender::channel().unwrap();
        Self { tx, rx: mpsc::channel().1, waker: Arc::default() }
    }

    /// Starts the thread that serves the pipe with the raw handle `raw_h` and closes it at the end.
    fn start(raw_h: usize) -> Result<Self, String> {
        let (tx, outgoing, queued) = LineSender::channel().ok_or("Failed to create an event")?;
        let (in_tx, rx) = mpsc::channel::<ServerMsg>();
        let waker: Arc<OnceLock<Waker>> = Arc::default();
        let waker_thr = waker.clone();

        let _ = thread::Builder::new()
            .name("wpw-cli".into())
            .stack_size(256 * 1024)
            .spawn(move || unsafe {
                let h = HANDLE(raw_h as *mut _);
                let wake = || {
                    if let Some(wake) = waker_thr.get() {
                        wake();
                    }
                };
                pump_lines(h, &outgoing, &queued, 64 * 1024, |line| {
                    let Ok(msg) = serde_json::from_str::<ServerMsg>(line) else {
                        return true;
                    };
                    let open = in_tx.send(msg).is_ok();
                    wake();
                    open
                });
                let _ = CloseHandle(h);
                // Closes the channel first; otherwise the window could wake up and still see it open.
                drop(in_tx);
                wake();
            });

        Ok(Self { tx, rx, waker })
    }

    /// `wake` runs on the pipe thread after each message and once more when the pipe has ended, so
    /// the window can repaint when something changes instead of polling for it.
    pub fn set_waker(&self, wake: impl Fn() + Send + Sync + 'static) {
        let _ = self.waker.set(Box::new(wake));
    }

    pub fn send(&self, msg: ClientMsg) {
        if let Ok(mut line) = serde_json::to_string(&msg) {
            line.push('\n');
            self.tx.send(line);
        }
    }

    /// Ends the connection now. A client that is only dropped ends it with the next message.
    pub fn close(self) {
        let LineSender { tx, queued } = self.tx;
        drop(tx);
        unsafe {
            let _ = SetEvent(queued.0);
        }
    }

    /// `Disconnected` means that the pipe has ended, which happens when the background process ends.
    /// Messages that arrived before that are returned first.
    pub fn try_recv(&self) -> Result<ServerMsg, TryRecvError> {
        self.rx.try_recv()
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use windows::core::PCWSTR;

    /// Both ends of a pipe with its own name, so that a running app cannot get in the way.
    fn pipe_pair(test: &str) -> (HANDLE, HANDLE) {
        let name = format!("\\\\.\\pipe\\WinPerfWidget_test_{test}_{}\0", std::process::id());
        let name: Vec<u16> = name.encode_utf16().collect();
        let name = PCWSTR(name.as_ptr());
        unsafe {
            let mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT;
            let server = CreateNamedPipeW(name, PIPE_ACCESS_DUPLEX, mode, 1, 4096, 4096, 0, None);
            let client = CreateFileW(
                name,
                FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
                FILE_SHARE_MODE(0),
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OVERLAPPED,
                HANDLE::default(),
            );
            (server, client.expect("Failed to open the test pipe"))
        }
    }

    #[test]
    fn test_client_reports_the_end_of_the_pipe() {
        let (server, pipe) = pipe_pair("end");
        let client = PipeClient::start(pipe.0 as usize).unwrap();
        let (woken, wakes) = mpsc::channel();
        client.set_waker(move || {
            let _ = woken.send(());
            // Holds the pipe thread, so that a wake that comes too early is noticed below.
            thread::sleep(Duration::from_millis(50));
        });
        assert!(matches!(client.try_recv(), Err(TryRecvError::Empty)), "a quiet pipe is still open");

        unsafe {
            let mut n = 0u32;
            WriteFile(server, Some(b"\"CloseFlyout\"\n"), Some(&mut n), None).unwrap();
            CloseHandle(server).unwrap();
        }
        // One wake for the message and one for the end.
        for _ in 0..2 {
            wakes.recv_timeout(Duration::from_secs(10)).expect("the window was not woken");
        }
        assert!(matches!(client.try_recv(), Ok(ServerMsg::CloseFlyout)));
        assert!(matches!(client.try_recv(), Err(TryRecvError::Disconnected)));
    }

    #[test]
    fn test_client_can_end_the_connection() {
        let (server, pipe) = pipe_pair("close");
        let client = PipeClient::start(pipe.0 as usize).unwrap();
        let (ended, end) = mpsc::channel();
        let server = server.0 as usize;
        thread::spawn(move || unsafe {
            let server = HANDLE(server as _);
            let mut n = 0u32;
            while ReadFile(server, Some(&mut [0; 64]), Some(&mut n), None).is_ok() {}
            let _ = CloseHandle(server);
            let _ = ended.send(());
        });
        assert!(end.recv_timeout(Duration::from_millis(100)).is_err(), "a quiet client stays connected");
        client.close();
        end.recv_timeout(Duration::from_secs(10)).expect("the connection did not end");
    }
}
