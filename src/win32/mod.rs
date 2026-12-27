pub mod dwm;
pub mod pill;
pub mod tray;

use crate::config::{app_data_dir, load_config_from, save_config_to, AppConfig, PillAnchor, PillClickAction};
use crate::format::format_temp;
use crate::history::HistoryStore;
use crate::ipc::{send_reply, spawn_pipe_server, ClientMsg, IpcBroadcaster, ServerMsg};
use crate::model::{now_unix_ms, HardwareInventory, HistoryRange, MonitorInfo, TelemetrySample};
use crate::telemetry::system_state::set_launch_at_startup;
use crate::telemetry::TelemetryCollector;
use dwm::enumerate_monitors;
use pill::PillWindow;
use std::cell::RefCell;
use std::process::{Child, Command};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};
use tray::{TrayIcon, WM_TRAY_ICON};
use windows::core::w;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, DispatchMessageW, GetCursorPos, PeekMessageW,
    PostQuitMessage, RegisterClassExW, SetForegroundWindow, SetTimer, KillTimer,
    TrackPopupMenu, TranslateMessage, DefWindowProcW, CS_HREDRAW, CS_VREDRAW,
    MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, PM_REMOVE, TPM_BOTTOMALIGN,
    TPM_LEFTALIGN, TPM_RETURNCMD, WM_DESTROY, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEMOVE,
    WM_RBUTTONUP, WM_TIMER, WM_LBUTTONDOWN, WNDCLASSEXW,
};

const WM_MOUSELEAVE_CODE: u32 = 0x02A3;
const TIMER_HOVER_OPEN: usize = 1;
const TIMER_ZORDER: usize = 2;

const CMD_OPEN_FLYOUT: u32 = 1001;
const CMD_OPEN_DASHBOARD: u32 = 1002;
const CMD_CUSTOMIZE: u32 = 1003;
const CMD_ABOUT: u32 = 1006;
const CMD_TOGGLE_PILL: u32 = 1004;
const CMD_PAUSE: u32 = 1005;
const CMD_PRESET_LIGHT: u32 = 1010;
const CMD_PRESET_DARK: u32 = 1011;
const CMD_PRESET_CYBER: u32 = 1012;
const CMD_QUIT: u32 = 1099;

struct DaemonState {
    config: AppConfig,
    inventory: HardwareInventory,
    monitors: Vec<MonitorInfo>,
    latest: Option<TelemetrySample>,
    history: HistoryStore,
    broadcaster: IpcBroadcaster,
    pill: PillWindow,
    tray: TrayIcon,
    paused: bool,
    flyout_child: Option<Child>,
    dashboard_child: Option<Child>,
    last_flyout_closed_ms: u64,
    dragging: bool,
    drag_start_cursor: (i32, i32),
    drag_start_pill: (i32, i32),
    did_drag: bool,
    quit_requested: bool,
}

thread_local! {
    static STATE: RefCell<Option<DaemonState>> = const { RefCell::new(None) };
}

fn spawn_ui_child(mode: &str, tab: Option<&str>) -> Option<Child> {
    let exe = std::env::current_exe().ok()?;
    let ui_exe = exe.with_file_name("winperfwidget-ui.exe");
    let mut cmd = Command::new(ui_exe);
    cmd.arg("--ui").arg(mode);
    if let Some(t) = tab {
        cmd.arg("--tab").arg(t);
    }
    cmd.spawn().ok()
}

impl DaemonState {
    fn reap_children(&mut self) {
        if let Some(ref mut ch) = self.flyout_child {
            if let Ok(Some(_)) = ch.try_wait() {
                self.flyout_child = None;
                self.last_flyout_closed_ms = now_unix_ms();
            }
        }
        if let Some(ref mut ch) = self.dashboard_child {
            if let Ok(Some(_)) = ch.try_wait() {
                self.dashboard_child = None;
            }
        }
    }

    fn is_flyout_open(&mut self) -> bool {
        self.reap_children();
        self.flyout_child.is_some()
    }

    fn toggle_flyout(&mut self, from_click: bool) {
        if self.is_flyout_open() {
            self.broadcaster.broadcast(&ServerMsg::CloseFlyout);
            self.last_flyout_closed_ms = now_unix_ms();
            return;
        }
        if from_click && now_unix_ms().saturating_sub(self.last_flyout_closed_ms) < 250 {
            return;
        }
        self.flyout_child = spawn_ui_child("flyout", None);
    }

    fn open_dashboard(&mut self, tab: Option<&str>) {
        self.reap_children();
        if self.dashboard_child.is_some() {
            if let Some(t) = tab {
                self.broadcaster.broadcast(&ServerMsg::NavigateTab(t.to_string()));
            }
        } else {
            self.dashboard_child = spawn_ui_child("dashboard", tab);
        }
    }

    fn show_context_menu(&mut self, hwnd: HWND) {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return;
            };
            let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN_FLYOUT as usize, w!("Open Flyout"));
            let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN_DASHBOARD as usize, w!("Open Full Dashboard"));
            let _ = AppendMenuW(menu, MF_STRING, CMD_CUSTOMIZE as usize, w!("Customize WinPerfWidget..."));
            let _ = AppendMenuW(menu, MF_STRING, CMD_ABOUT as usize, w!("About & Privacy..."));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(menu, MF_STRING, CMD_PRESET_LIGHT as usize, w!("Theme: Windows 11 Light"));
            let _ = AppendMenuW(menu, MF_STRING, CMD_PRESET_DARK as usize, w!("Theme: Windows 11 Dark"));
            let _ = AppendMenuW(menu, MF_STRING, CMD_PRESET_CYBER as usize, w!("Theme: Cyber Telemetry"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(
                menu,
                MF_STRING | if self.config.pill.enabled { MF_CHECKED } else { MF_UNCHECKED },
                CMD_TOGGLE_PILL as usize,
                w!("Show Taskbar Pill"),
            );
            let _ = AppendMenuW(
                menu,
                MF_STRING | if self.paused { MF_CHECKED } else { MF_UNCHECKED },
                CMD_PAUSE as usize,
                w!("Pause Telemetry"),
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT as usize, w!("Quit WinPerfWidget"));

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                hwnd,
                None,
            );
            let _ = DestroyMenu(menu);

            match cmd.0 as u32 {
                CMD_OPEN_FLYOUT => self.toggle_flyout(false),
                CMD_OPEN_DASHBOARD => self.open_dashboard(None),
                CMD_CUSTOMIZE => self.open_dashboard(Some("customize")),
                CMD_ABOUT => self.open_dashboard(Some("about")),
                CMD_TOGGLE_PILL => {
                    self.config.pill.enabled = !self.config.pill.enabled;
                    let _ = save_config_to(&app_data_dir(), &self.config);
                    self.pill.set_visible(self.config.pill.enabled);
                    self.broadcaster.broadcast(&ServerMsg::ConfigUpdated(Box::new(self.config.clone())));
                }
                CMD_PAUSE => {
                    self.paused = !self.paused;
                    self.broadcaster.broadcast(&ServerMsg::PausedChanged(self.paused));
                }
                CMD_PRESET_LIGHT => self.apply_quick_preset("win11-light"),
                CMD_PRESET_DARK => self.apply_quick_preset("win11-dark"),
                CMD_PRESET_CYBER => self.apply_quick_preset("cyber-telemetry"),
                CMD_QUIT => {
                    self.quit_requested = true;
                }
                _ => {}
            }
        }
    }

    fn apply_quick_preset(&mut self, id: &str) {
        self.config.apply_preset(id);
        let _ = save_config_to(&app_data_dir(), &self.config);
        self.pill.render(&self.config, self.latest.as_ref(), &self.monitors);
        self.broadcaster
            .broadcast(&ServerMsg::ConfigUpdated(Box::new(self.config.clone())));
    }
}

unsafe extern "system" fn pill_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            let mut should_arm_timer = None;
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    if st.dragging {
                        let mut pt = POINT::default();
                        let _ = GetCursorPos(&mut pt);
                        let dx = pt.x - st.drag_start_cursor.0;
                        let dy = pt.y - st.drag_start_cursor.1;
                        if dx.abs() > 3 || dy.abs() > 3 {
                            st.did_drag = true;
                        }
                        st.config.pill.floating_x = st.drag_start_pill.0 + dx;
                        st.config.pill.floating_y = st.drag_start_pill.1 + dy;
                        st.pill.render(&st.config, st.latest.as_ref(), &st.monitors);
                        return;
                    }
                    if !st.pill.hovered {
                        st.pill.hovered = true;
                        st.pill.render(&st.config, st.latest.as_ref(), &st.monitors);
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut tme);
                        if st.config.pill.open_on_hover && !st.is_flyout_open() {
                            should_arm_timer = Some(st.config.pill.hover_delay_ms.max(80));
                        }
                    }
                }
            });
            if let Some(ms) = should_arm_timer {
                let _ = SetTimer(hwnd, TIMER_HOVER_OPEN, ms, None);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE_CODE => {
            let _ = KillTimer(hwnd, TIMER_HOVER_OPEN);
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.pill.hovered = false;
                    st.pill.render(&st.config, st.latest.as_ref(), &st.monitors);
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    if st.config.pill.anchor == PillAnchor::Floating {
                        let mut pt = POINT::default();
                        let _ = GetCursorPos(&mut pt);
                        st.dragging = true;
                        st.did_drag = false;
                        st.drag_start_cursor = (pt.x, pt.y);
                        let r = st.pill.current_rect();
                        st.drag_start_pill = (r.0, r.1);
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let _ = KillTimer(hwnd, TIMER_HOVER_OPEN);
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    if st.dragging {
                        st.dragging = false;
                        if st.did_drag {
                            let _ = save_config_to(&app_data_dir(), &st.config);
                            st.broadcaster
                                .broadcast(&ServerMsg::ConfigUpdated(Box::new(st.config.clone())));
                            return;
                        }
                    }
                    match st.config.pill.click_action {
                        PillClickAction::ToggleFlyout => st.toggle_flyout(true),
                        PillClickAction::OpenDashboard => st.open_dashboard(None),
                    }
                }
            });
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.open_dashboard(None);
                }
            });
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.show_context_menu(hwnd);
                }
            });
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_HOVER_OPEN {
                let _ = KillTimer(hwnd, TIMER_HOVER_OPEN);
                STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        if st.pill.hovered && !st.is_flyout_open() {
                            st.toggle_flyout(false);
                        }
                    }
                });
            } else if wparam.0 == TIMER_ZORDER {
                STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.reap_children();
                        st.monitors = enumerate_monitors();
                        let fs_hide = st.config.pill.auto_hide_fullscreen
                            && st.latest.as_ref().map(|s| s.system.is_fullscreen).unwrap_or(false);
                        st.pill.set_visible(st.config.pill.enabled && !fs_hide);
                        st.pill.keep_on_top();
                    }
                });
            }
            LRESULT(0)
        }
        WM_TRAY_ICON => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            if ev == WM_LBUTTONUP {
                STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.toggle_flyout(false);
                    }
                });
            } else if ev == WM_RBUTTONUP {
                STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.show_context_menu(hwnd);
                    }
                });
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn run_daemon(initial_dashboard_tab: Option<String>) {
    let data_dir = app_data_dir();
    let config = load_config_from(&data_dir);
    let monitors = enumerate_monitors();
    let history = HistoryStore::new(&data_dir, config.telemetry.retention_days);
    let broadcaster = IpcBroadcaster::default();
    let ipc_rx = spawn_pipe_server(broadcaster.clone());

    // Register Win32 class
    let class_name = w!("WinPerfWidgetPillClass");
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(pill_wndproc),
            hInstance: hinst,
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
    }

    let mut pill = PillWindow::new(class_name.as_ptr()).expect("Failed to create taskbar pill");
    let tray = TrayIcon::new(pill.hwnd);

    // Start telemetry collector on background thread so Win32 UI stays 100% instant
    let (sample_tx, sample_rx): (_, Receiver<TelemetrySample>) = mpsc::channel();
    let (inv_tx, inv_rx) = mpsc::channel::<HardwareInventory>();
    let interval_shared = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(
        config.telemetry.poll_interval_ms.max(250),
    ));
    let paused_shared = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let nvml_shared = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
        config.telemetry.always_on_nvml,
    ));
    let interval_thr = interval_shared.clone();
    let paused_thr = paused_shared.clone();
    let nvml_thr = nvml_shared.clone();
    let init_nvml = config.telemetry.always_on_nvml;

    let _ = thread::Builder::new()
        .name("wpw-telem".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            let mut collector = TelemetryCollector::new(init_nvml);
            let _ = inv_tx.send(collector.inventory().clone());
            // Prime PDH rate counters
            thread::sleep(Duration::from_millis(250));
            loop {
                let start = Instant::now();
                collector.set_always_on_nvml(nvml_thr.load(std::sync::atomic::Ordering::Relaxed));
                if !paused_thr.load(std::sync::atomic::Ordering::Relaxed) {
                    let s = collector.sample();
                    if sample_tx.send(s).is_err() {
                        break;
                    }
                }
                let target_ms = interval_thr.load(std::sync::atomic::Ordering::Relaxed).max(250);
                let elapsed = start.elapsed();
                let target = Duration::from_millis(target_ms as u64);
                if elapsed < target {
                    thread::sleep(target - elapsed);
                }
            }
        });

    let inventory = inv_rx.recv().unwrap_or_default();
    // Coalesce startup allocations cleanly and return any full unused heap pages to Windows.
    unsafe {
        let heap = windows::Win32::System::Memory::GetProcessHeap();
        if let Ok(h) = heap {
            let _ = windows::Win32::System::Memory::HeapCompact(h, windows::Win32::System::Memory::HEAP_FLAGS(0));
        }
    }
    pill.render(&config, None, &monitors);
    pill.set_visible(config.pill.enabled);

    unsafe {
        let _ = SetTimer(pill.hwnd, TIMER_ZORDER, 2000, None);
    }

    STATE.with(|cell| {
        *cell.borrow_mut() = Some(DaemonState {
            config,
            inventory,
            monitors,
            latest: None,
            history,
            broadcaster,
            pill,
            tray,
            paused: false,
            flyout_child: None,
            dashboard_child: None,
            last_flyout_closed_ms: 0,
            dragging: false,
            drag_start_cursor: (0, 0),
            drag_start_pill: (0, 0),
            did_drag: false,
            quit_requested: false,
        });
    });

    if let Some(tab) = initial_dashboard_tab {
        STATE.with(|cell| {
            if let Some(st) = cell.borrow_mut().as_mut() {
                st.open_dashboard(Some(&tab));
            }
        });
    }

    // Main Win32 message + telemetry pump loop
    let mut msg = MSG::default();
    loop {
        unsafe {
            while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        let mut should_quit = false;

        // Drain incoming telemetry samples
        while let Ok(sample) = sample_rx.try_recv() {
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.history.push(&sample, &st.config.alerts);
                    st.pill.push_sample(&sample);
                    let fs_hide = st.config.pill.auto_hide_fullscreen && sample.system.is_fullscreen;
                    st.pill.set_visible(st.config.pill.enabled && !fs_hide);
                    if st.pill.visible {
                        st.pill.render(&st.config, Some(&sample), &st.monitors);
                    }
                    let gpu_part = sample
                        .gpus
                        .first()
                        .map(|g| {
                            let temp = g
                                .temp_c
                                .map(|t| format!(" {}", format_temp(t, st.config.telemetry.temp_unit)))
                                .unwrap_or_default();
                            format!(" | GPU {:.0}%{}", g.util_pct, temp)
                        })
                        .unwrap_or_default();
                    let tip = format!(
                        "WinPerfWidget — CPU {:.0}% | RAM {:.0}%{}",
                        sample.cpu.total_pct, sample.memory.used_pct, gpu_part
                    );
                    st.tray.update_tooltip(&tip);
                    st.broadcaster.broadcast(&ServerMsg::Sample(Box::new(sample.clone())));
                    st.latest = Some(sample);
                }
            });
        }

        // Drain incoming IPC messages
        while let Ok(ev) = ipc_rx.try_recv() {
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    match ev.msg {
                        ClientMsg::Hello { .. } | ClientMsg::RequestSnapshot => {
                            let init = ServerMsg::Init {
                                inventory: Box::new(st.inventory.clone()),
                                config: Box::new(st.config.clone()),
                                monitors: st.monitors.clone(),
                                latest: st.latest.clone().map(Box::new),
                                recent_spikes: st.history.recent_spikes(40),
                                paused: st.paused,
                                pill_rect: st.pill.current_rect(),
                            };
                            send_reply(&ev.reply_tx, &init);
                        }
                        ClientMsg::QueryHistory {
                            req_id,
                            range,
                            from_ts,
                            to_ts,
                        } => {
                            let res = st.history.query(range, from_ts, to_ts);
                            send_reply(
                                &ev.reply_tx,
                                &ServerMsg::HistoryResult {
                                    req_id,
                                    result: Box::new(res),
                                },
                            );
                        }
                        ClientMsg::ExportHistory {
                            req_id,
                            range,
                            from_ts,
                            to_ts,
                            format,
                        } => {
                            let content = if format == "json" {
                                st.history.export_json(range, from_ts, to_ts)
                            } else {
                                st.history.export_csv(range, from_ts, to_ts)
                            };
                            send_reply(
                                &ev.reply_tx,
                                &ServerMsg::ExportResult {
                                    req_id,
                                    format,
                                    content,
                                },
                            );
                        }
                        ClientMsg::ClearHistory => {
                            st.history.clear();
                        }
                        ClientMsg::UpdateConfig(new_cfg) => {
                            let old_startup = st.config.telemetry.launch_at_startup;
                            st.config = *new_cfg;
                            if st.config.telemetry.launch_at_startup != old_startup {
                                set_launch_at_startup(st.config.telemetry.launch_at_startup);
                            }
                            interval_shared.store(
                                st.config.telemetry.poll_interval_ms.max(250),
                                std::sync::atomic::Ordering::Relaxed,
                            );
                            nvml_shared.store(
                                st.config.telemetry.always_on_nvml,
                                std::sync::atomic::Ordering::Relaxed,
                            );
                            let _ = save_config_to(&data_dir, &st.config);
                            st.pill.set_visible(st.config.pill.enabled);
                            st.pill.render(&st.config, st.latest.as_ref(), &st.monitors);
                            st.broadcaster
                                .broadcast(&ServerMsg::ConfigUpdated(Box::new(st.config.clone())));
                        }
                        ClientMsg::SetPaused(p) => {
                            st.paused = p;
                            paused_shared.store(p, std::sync::atomic::Ordering::Relaxed);
                            st.broadcaster.broadcast(&ServerMsg::PausedChanged(p));
                        }
                        ClientMsg::OpenDashboard { tab } => {
                            st.open_dashboard(tab.as_deref());
                        }
                        ClientMsg::ToggleFlyout => {
                            st.toggle_flyout(false);
                        }
                        ClientMsg::FlyoutClosed => {
                            st.last_flyout_closed_ms = now_unix_ms();
                        }
                        ClientMsg::QuitDaemon => {
                            st.quit_requested = true;
                        }
                    }
                }
            });
        }

        STATE.with(|cell| {
            if let Some(st) = cell.borrow().as_ref() {
                if st.quit_requested {
                    should_quit = true;
                }
            }
        });

        if should_quit {
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.history.save_raw_checkpoint();
                    let _ = save_config_to(&data_dir, &st.config);
                }
            });
            // Explicitly drop Direct2D/COM/HWND/NVML before thread teardown.
            STATE.with(|cell| {
                *cell.borrow_mut() = None;
            });
            break;
        }

        thread::sleep(Duration::from_millis(16));
    }

    let _ = HistoryRange::M1;
}
