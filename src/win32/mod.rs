pub mod dwm;
pub mod pill;
pub mod tray;

use crate::config::{
    app_data_dir, load_config_from, save_config_to, AlertRule, AlertsConfig, AppConfig, PillAnchor,
    PillClickAction, TempUnit,
};
use crate::format::format_temp;
use crate::history::{HistoryStore, SPIKE_COOLDOWN_MS};
use crate::ipc::{send_reply, spawn_pipe_server, ClientMsg, IpcBroadcaster, ServerMsg};
use crate::model::{
    now_unix_ms, HardwareInventory, HistoryRange, MonitorInfo, SystemStateSample, TelemetrySample,
};
use crate::telemetry::system_state::{is_msix_packaged, query_theme_state, set_launch_at_startup};
use crate::telemetry::TelemetryCollector;
use dwm::enumerate_monitors;
use pill::PillWindow;
use std::cell::RefCell;
use std::ffi::c_void;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tray::{TrayIcon, WM_TRAY_ICON};
use windows::core::{s, w, HRESULT};
use windows::Win32::Foundation::{FreeLibrary, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, AppendMenuW, ChangeWindowMessageFilterEx, CreatePopupMenu,
    DestroyMenu, DispatchMessageW, GetClassNameW, GetCursorPos, GetForegroundWindow, GetMessageW,
    GetWindow, GetWindowLongPtrW, IsIconic, IsWindowVisible, LoadCursorW, PostMessageW,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetCoalescableTimer, SetForegroundWindow,
    SetTimer, KillTimer,
    TrackPopupMenu, TranslateMessage, DefWindowProcW, CS_HREDRAW, CS_VREDRAW, IDC_ARROW,
    MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, MSGFLT_ALLOW, TPM_BOTTOMALIGN,
    TPM_LEFTALIGN, TPM_RETURNCMD, WM_APP, WM_DESTROY, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEMOVE,
    WM_RBUTTONUP, WM_TIMER, WM_LBUTTONDOWN, WNDCLASSEXW, GWL_EXSTYLE, GW_HWNDNEXT, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

const WM_MOUSELEAVE_CODE: u32 = 0x02A3;
/// Posted by the collector and pipe threads after they queue something for the UI thread.
const WM_WAKE: u32 = WM_APP + 102;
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
    /// Timestamp of the sample the tray tooltip shows.
    tip_ts: u64,
    history: HistoryStore,
    broadcaster: IpcBroadcaster,
    pill: PillWindow,
    tray: TrayIcon,
    paused: bool,
    /// Read by the collector thread.
    paused_shared: Arc<AtomicBool>,
    flyout_child: Option<Child>,
    dashboard_child: Option<Child>,
    last_flyout_closed_ms: u64,
    dragging: bool,
    drag_start_cursor: (i32, i32),
    drag_start_pill: (i32, i32),
    did_drag: bool,
    /// Whether the Widgets board was open when the mouse button went down on the pill.
    board_was_open: bool,
    quit_requested: bool,
}

/// What the collector thread sends to the UI thread.
enum Reading {
    Sample(Box<TelemetrySample>),
    /// A theme or taskbar setting of Windows has changed.
    System(SystemStateSample),
}

static WAKE_HWND: AtomicIsize = AtomicIsize::new(0);
/// Number of the message that Explorer broadcasts when it has created the taskbar.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

fn wake_ui() {
    let h = WAKE_HWND.load(Ordering::Acquire);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), WM_WAKE, WPARAM(0), LPARAM(0));
        }
    }
}

/// True when the history store is about to record a spike for this sample, so that it needs a current
/// process list. Follows the store's rule of one spike per reading and cooldown.
fn spike_due(last: &mut [u64; 32], a: &AlertsConfig, s: &TelemetrySample) -> bool {
    let mut due = false;
    let mut check = |slot: usize, r: &AlertRule, v: f32| {
        let last = &mut last[slot.min(31)];
        let over = r.enabled && v >= r.warning.min(r.critical);
        if over && s.ts.saturating_sub(*last) >= SPIKE_COOLDOWN_MS {
            *last = s.ts;
            due = true;
        }
    };
    check(0, &a.cpu_pct, s.cpu.total_pct);
    check(1, &a.mem_pct, s.memory.used_pct);
    if let Some(g) = s.gpus.first() {
        check(2, &a.gpu_pct, g.util_pct);
        if let Some(t) = g.temp_c {
            check(3, &a.gpu_temp_c, t);
        }
    }
    for (i, d) in s.disks.iter().enumerate() {
        check(4 + i, &a.disk_pct, d.active_pct);
    }
    due
}

thread_local! {
    static STATE: RefCell<Option<DaemonState>> = const { RefCell::new(None) };
}

/// Runs `f` on the daemon state. Skips it if the state is in use, which would mean Windows
/// re-entered the window procedure; a panic there would end the process.
fn with_state(f: impl FnOnce(&mut DaemonState)) {
    STATE.with(|cell| {
        if let Ok(mut state) = cell.try_borrow_mut() {
            if let Some(st) = state.as_mut() {
                f(st);
            }
        }
    });
}

fn spawn_ui_child(mode: &str, tab: Option<&str>) -> Option<Child> {
    let exe = std::env::current_exe().ok()?;
    let ui_exe = exe.with_file_name("winperf-ui.exe");
    let mut cmd = Command::new(ui_exe);
    cmd.arg("--ui").arg(mode);
    if let Some(t) = tab {
        cmd.arg("--tab").arg(t);
    }
    cmd.spawn().ok()
}

/// Whether the Widgets board is open. It closes as soon as another window becomes the active one.
fn widgets_board_is_open() -> bool {
    let mut class = [0u16; 32];
    let len = unsafe { GetClassNameW(GetForegroundWindow(), &mut class) }.max(0) as usize;
    class[..len] == *unsafe { w!("WindowsDashboard").as_wide() }
}

/// The app window below the open Widgets board, which was the active one before it as a rule.
fn window_below_board() -> Option<HWND> {
    type GetAttribute = unsafe extern "system" fn(HWND, u32, *mut c_void, u32) -> HRESULT;
    const DWMWA_CLOAKED: u32 = 14;
    unsafe {
        // Nothing else here needs this library, so it is not kept in memory.
        let dwm = LoadLibraryExW(w!("dwmapi.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let get: Option<GetAttribute> = std::mem::transmute(GetProcAddress(dwm, s!("DwmGetWindowAttribute")));
        // Apps in the background and on other virtual desktops count as visible, but are cloaked.
        let is_cloaked = |hwnd| {
            let mut cloaked = 0u32;
            get.is_some_and(|get| get(hwnd, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4).is_ok()) && cloaked != 0
        };
        let is_app = |hwnd| {
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            style & (WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0 == 0
                && IsWindowVisible(hwnd).as_bool()
                && !IsIconic(hwnd).as_bool()
                && !is_cloaked(hwnd)
        };
        // Windows can be reordered during the walk, so it is bounded.
        let next = |hwnd: &HWND| GetWindow(*hwnd, GW_HWNDNEXT).ok().filter(|h| !h.is_invalid());
        let found = std::iter::successors(Some(GetForegroundWindow()), next).take(2000).find(|&hwnd| is_app(hwnd));
        let _ = FreeLibrary(dwm);
        found
    }
}

/// Text for the tray tooltip: the latest reading, or a placeholder until there is one.
fn tray_tooltip(latest: Option<&TelemetrySample>, unit: TempUnit) -> String {
    let Some(sample) = latest else {
        return "Performance — Starting...".to_string();
    };
    let gpu_part = sample
        .gpus
        .first()
        .map(|g| {
            let temp = g
                .temp_c
                .map(|t| format!(" {}", format_temp(t, unit)))
                .unwrap_or_default();
            format!(" | GPU {:.0}%{}", g.util_pct, temp)
        })
        .unwrap_or_default();
    format!(
        "Performance — CPU {:.0}% | RAM {:.0}%{}",
        sample.cpu.total_pct, sample.memory.used_pct, gpu_part
    )
}

impl DaemonState {
    /// The shell reports mouse moves over the tray icon, so the text is only built when it can be seen.
    fn refresh_tooltip(&mut self) {
        let Some(sample) = &self.latest else { return };
        if self.tip_ts == sample.ts {
            return;
        }
        self.tip_ts = sample.ts;
        self.tray.update_tooltip(&tray_tooltip(Some(sample), self.config.telemetry.temp_unit));
    }

    /// Explorer forgets every tray icon when it restarts. The icon returns with the latest reading,
    /// because while telemetry is paused no newer sample comes to replace a placeholder.
    fn restore_tray_icon(&mut self) {
        let tip = tray_tooltip(self.latest.as_ref(), self.config.telemetry.temp_unit);
        self.tray.add(&tip);
        self.tip_ts = self.latest.as_ref().map_or(0, |s| s.ts);
    }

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
        if let Some(child) = &self.dashboard_child {
            // Windows lets the process that was clicked choose the window in front, so that right is
            // passed on. The dashboard also simulates a key press to get it, but Windows drops that
            // while an elevated window is in front.
            let _ = unsafe { AllowSetForegroundWindow(child.id()) };
            self.broadcaster.broadcast(&ServerMsg::NavigateTab(tab.map(str::to_string)));
        } else {
            self.dashboard_child = spawn_ui_child("dashboard", tab);
        }
    }

    /// Runs the left click on the pill.
    fn click(&mut self) {
        match self.config.pill.click_action {
            // The board takes widgets from installed packages only.
            PillClickAction::OpenWidgets if is_msix_packaged() => self.toggle_widgets_board(),
            PillClickAction::OpenWidgets | PillClickAction::ToggleFlyout => self.toggle_flyout(true),
            PillClickAction::OpenDashboard => self.open_dashboard(None),
        }
    }

    /// Opens the Widgets board, or closes it again like a second click on the Weather button.
    fn toggle_widgets_board(&mut self) {
        if self.board_was_open {
            // The board closes when it is no longer active. The app below gets the keyboard back.
            let below = window_below_board().unwrap_or(self.pill.hwnd);
            let _ = unsafe { SetForegroundWindow(below) };
        } else if let Some(child) = spawn_ui_child("widgets-board", None) {
            // In a process of its own, because opening a link loads several megabytes of libraries.
            let _ = unsafe { AllowSetForegroundWindow(child.id()) };
        }
    }

    /// Whether the taskbar has the Widgets button. Without a sample, which is only so at launch, the
    /// settings are read here.
    fn widgets_button(&self) -> bool {
        self.latest.as_ref().map_or_else(|| query_theme_state().widgets_button, |s| s.system.widgets_button)
    }

    fn pill_is_wanted(&self) -> bool {
        let fullscreen = self.latest.as_ref().is_some_and(|s| s.system.is_fullscreen);
        self.config.pill.is_on(self.widgets_button()) && !(self.config.pill.auto_hide_fullscreen && fullscreen)
    }

    /// Draws the pill and shows it, or hides it.
    fn refresh_pill(&mut self) {
        let show = self.pill_is_wanted();
        if show {
            self.pill.render(&self.config, self.latest.as_ref(), &self.monitors);
        }
        self.pill.set_visible(show);
    }

    /// Keeps the pill visible on the taskbar.
    fn hold_pill_on_taskbar(&self) {
        let fullscreen = self.latest.as_ref().is_some_and(|s| s.system.is_fullscreen);
        self.pill.tie_to_taskbar(&self.config, &self.monitors, fullscreen);
        self.pill.keep_on_top();
    }

    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.paused_shared.store(paused, Ordering::Relaxed);
        self.broadcaster.broadcast(&ServerMsg::PausedChanged(paused));
    }

    fn run_menu_command(&mut self, cmd: u32) {
        match cmd {
            CMD_OPEN_FLYOUT => self.toggle_flyout(false),
            CMD_OPEN_DASHBOARD => self.open_dashboard(None),
            CMD_CUSTOMIZE => self.open_dashboard(Some("customize")),
            CMD_ABOUT => self.open_dashboard(Some("about")),
            CMD_TOGGLE_PILL => {
                self.config.pill.toggle(self.widgets_button());
                let _ = save_config_to(&app_data_dir(), &self.config);
                self.refresh_pill();
                self.broadcaster.broadcast(&ServerMsg::ConfigUpdated(Box::new(self.config.clone())));
            }
            CMD_PAUSE => self.set_paused(!self.paused),
            CMD_PRESET_LIGHT => self.apply_quick_preset("win11-light"),
            CMD_PRESET_DARK => self.apply_quick_preset("win11-dark"),
            CMD_PRESET_CYBER => self.apply_quick_preset("cyber-telemetry"),
            CMD_QUIT => self.quit_requested = true,
            _ => {}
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

/// Shows the right-click menu and runs what was picked.
///
/// `TrackPopupMenu` pumps messages until the menu closes, and the timer handler borrows `STATE`,
/// so `STATE` must not be borrowed while the menu is open.
fn show_context_menu(hwnd: HWND) {
    let mut flags = None;
    with_state(|st| flags = Some((st.config.pill.is_on(st.widgets_button()), st.paused)));
    let Some((pill_is_on, paused)) = flags else { return };
    let cmd = unsafe { track_context_menu(hwnd, pill_is_on, paused) };
    with_state(|st| st.run_menu_command(cmd));
}

unsafe fn track_context_menu(hwnd: HWND, pill_is_on: bool, paused: bool) -> u32 {
    let Ok(menu) = CreatePopupMenu() else {
        return 0;
    };
    let checked = |on: bool| MF_STRING | if on { MF_CHECKED } else { MF_UNCHECKED };
    let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN_FLYOUT as usize, w!("Open Quick View"));
    let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN_DASHBOARD as usize, w!("Open Full Dashboard"));
    let _ = AppendMenuW(menu, MF_STRING, CMD_CUSTOMIZE as usize, w!("Customize..."));
    let _ = AppendMenuW(menu, MF_STRING, CMD_ABOUT as usize, w!("About & Privacy..."));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
    let _ = AppendMenuW(menu, MF_STRING, CMD_PRESET_LIGHT as usize, w!("Theme: Windows 11 Light"));
    let _ = AppendMenuW(menu, MF_STRING, CMD_PRESET_DARK as usize, w!("Theme: Windows 11 Dark"));
    let _ = AppendMenuW(menu, MF_STRING, CMD_PRESET_CYBER as usize, w!("Theme: Cyber Telemetry"));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
    let _ = AppendMenuW(menu, checked(pill_is_on), CMD_TOGGLE_PILL as usize, w!("Show on Taskbar"));
    let _ = AppendMenuW(menu, checked(paused), CMD_PAUSE as usize, w!("Pause Telemetry"));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
    let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT as usize, w!("Quit"));

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let flags = TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD;
    let cmd = TrackPopupMenu(menu, flags, pt.x, pt.y, 0, hwnd, None);
    let _ = DestroyMenu(menu);
    cmd.0 as u32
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
            with_state(|st| {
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
            });
            if let Some(ms) = should_arm_timer {
                let _ = SetTimer(hwnd, TIMER_HOVER_OPEN, ms, None);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE_CODE => {
            let _ = KillTimer(hwnd, TIMER_HOVER_OPEN);
            with_state(|st| {
                st.pill.hovered = false;
                st.pill.render(&st.config, st.latest.as_ref(), &st.monitors);
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            with_state(|st| {
                st.board_was_open = widgets_board_is_open();
                if st.config.pill.anchor == PillAnchor::Floating {
                    let mut pt = POINT::default();
                    let _ = GetCursorPos(&mut pt);
                    st.dragging = true;
                    st.did_drag = false;
                    st.drag_start_cursor = (pt.x, pt.y);
                    let r = st.pill.current_rect();
                    st.drag_start_pill = (r.0, r.1);
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let _ = KillTimer(hwnd, TIMER_HOVER_OPEN);
            with_state(|st| {
                if st.dragging {
                    st.dragging = false;
                    if st.did_drag {
                        let _ = save_config_to(&app_data_dir(), &st.config);
                        st.broadcaster
                            .broadcast(&ServerMsg::ConfigUpdated(Box::new(st.config.clone())));
                        return;
                    }
                }
                st.click();
            });
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            with_state(|st| {
                st.open_dashboard(None);
            });
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            show_context_menu(hwnd);
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_HOVER_OPEN {
                let _ = KillTimer(hwnd, TIMER_HOVER_OPEN);
                with_state(|st| {
                    if st.pill.hovered && !st.is_flyout_open() {
                        st.toggle_flyout(false);
                    }
                });
            } else if wparam.0 == TIMER_ZORDER {
                with_state(|st| {
                    st.reap_children();
                    st.monitors = enumerate_monitors();
                    st.pill.set_visible(st.pill_is_wanted());
                    st.hold_pill_on_taskbar();
                });
            }
            LRESULT(0)
        }
        WM_TRAY_ICON => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            if ev == WM_MOUSEMOVE {
                with_state(|st| {
                    st.refresh_tooltip();
                });
            } else if ev == WM_LBUTTONUP {
                with_state(|st| {
                    st.toggle_flyout(false);
                });
            } else if ev == WM_RBUTTONUP {
                show_context_menu(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ if msg == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            with_state(|st| {
                st.restore_tray_icon();
                st.hold_pill_on_taskbar();
            });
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
    let ipc_rx = spawn_pipe_server(broadcaster.clone(), wake_ui);

    // Register Win32 class
    let class_name = w!("WinPerfWidgetPillClass");
    unsafe {
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(pill_wndproc),
            hInstance: hinst,
            // Without a cursor here, the busy cursor of the start of the program would stay.
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
    }

    let mut pill = PillWindow::new(class_name.as_ptr()).expect("Failed to create taskbar pill");
    WAKE_HWND.store(pill.hwnd.0 as isize, Ordering::Release);
    unsafe {
        // Shell_NotifyIconW lets this message through to an elevated app by itself, but not while
        // there is no taskbar yet.
        let msg = TASKBAR_CREATED.load(Ordering::Relaxed);
        let _ = ChangeWindowMessageFilterEx(pill.hwnd, msg, MSGFLT_ALLOW, None);
    }
    let tray = TrayIcon::new(pill.hwnd, &tray_tooltip(None, config.telemetry.temp_unit));

    // Start telemetry collector on background thread so Win32 UI stays 100% instant
    let (reading_tx, reading_rx): (_, Receiver<Reading>) = mpsc::channel();
    let (inv_tx, inv_rx) = mpsc::channel::<HardwareInventory>();
    let interval_shared = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(
        config.telemetry.poll_interval_ms.max(250),
    ));
    let paused_shared = Arc::new(AtomicBool::new(false));
    let nvml_shared = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
        config.telemetry.always_on_nvml,
    ));
    let interval_thr = interval_shared.clone();
    let paused_thr = paused_shared.clone();
    let nvml_thr = nvml_shared.clone();
    let alerts_shared = Arc::new(Mutex::new(config.alerts.clone()));
    let alerts_thr = alerts_shared.clone();
    let clients_thr = broadcaster.clone();
    let init_nvml = config.telemetry.always_on_nvml;

    let _ = thread::Builder::new()
        .name("wpw-telem".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            let mut collector = TelemetryCollector::new(init_nvml);
            let mut spike_ts = [0u64; 32];
            let _ = inv_tx.send(collector.inventory().clone());
            // Prime PDH rate counters
            thread::sleep(Duration::from_millis(250));
            loop {
                let start = Instant::now();
                collector.set_always_on_nvml(nvml_thr.load(std::sync::atomic::Ordering::Relaxed));
                if !paused_thr.load(std::sync::atomic::Ordering::Relaxed) {
                    let live = clients_thr.client_count() > 0;
                    let s = collector.sample(live, |s| spike_due(&mut spike_ts, &alerts_thr.lock().unwrap(), s));
                    if reading_tx.send(Reading::Sample(Box::new(s))).is_err() {
                        break;
                    }
                    wake_ui();
                }
                let target_ms = interval_thr.load(std::sync::atomic::Ordering::Relaxed).max(250);
                let target = Duration::from_millis(target_ms as u64);
                // The taskbar shows a changed setting at once, and so does the pill. Only one change
                // is passed on early per reading, however often a program writes to those settings.
                if let Some(system) = collector.wait_for_setting(target.saturating_sub(start.elapsed())) {
                    let _ = reading_tx.send(Reading::System(system));
                    wake_ui();
                }
                let elapsed = start.elapsed();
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
    pill.tie_to_taskbar(&config, &monitors, false);
    pill.set_visible(config.pill.is_on(query_theme_state().widgets_button));

    unsafe {
        // Up to 1 s of slack lets Windows fold this into a wakeup that happens anyway.
        let _ = SetCoalescableTimer(pill.hwnd, TIMER_ZORDER, 2000, None, 1000);
    }

    STATE.with(|cell| {
        *cell.borrow_mut() = Some(DaemonState {
            config,
            inventory,
            monitors,
            latest: None,
            tip_ts: 0,
            history,
            broadcaster,
            pill,
            tray,
            paused: false,
            paused_shared,
            flyout_child: None,
            dashboard_child: None,
            last_flyout_closed_ms: 0,
            dragging: false,
            drag_start_cursor: (0, 0),
            drag_start_pill: (0, 0),
            did_drag: false,
            board_was_open: false,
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

    // Main Win32 message + telemetry pump loop. Blocks until there is input, a timer, or a WM_WAKE.
    let mut msg = MSG::default();
    loop {
        // 0 is WM_QUIT and -1 an error; both end the loop through the normal shutdown path.
        let mut should_quit = unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0) }.0 <= 0;
        if !should_quit {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        // Drain incoming telemetry samples
        while let Ok(reading) = reading_rx.try_recv() {
            STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    match reading {
                        Reading::Sample(sample) => {
                            st.history.push(&sample, &st.config.alerts);
                            st.pill.push_sample(&sample);
                            if st.broadcaster.client_count() > 0 {
                                st.broadcaster.broadcast(&ServerMsg::Sample(sample.clone()));
                            }
                            st.latest = Some(*sample);
                        }
                        Reading::System(system) => {
                            if let Some(latest) = &mut st.latest {
                                latest.system = system;
                            }
                        }
                    }
                    st.refresh_pill();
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
                            *alerts_shared.lock().unwrap() = st.config.alerts.clone();
                            let _ = save_config_to(&data_dir, &st.config);
                            st.refresh_pill();
                            st.hold_pill_on_taskbar();
                            st.broadcaster
                                .broadcast(&ServerMsg::ConfigUpdated(Box::new(st.config.clone())));
                        }
                        ClientMsg::SetPaused(p) => {
                            st.set_paused(p);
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
                    let _ = save_config_to(&data_dir, &st.config);
                }
            });
            // Explicitly drop Direct2D/COM/HWND/NVML before thread teardown.
            STATE.with(|cell| {
                *cell.borrow_mut() = None;
            });
            break;
        }
    }

    let _ = HistoryRange::M1;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::GpuSample;

    #[test]
    fn test_tray_tooltip() {
        assert_eq!(tray_tooltip(None, TempUnit::Celsius), "Performance — Starting...");

        let mut s = TelemetrySample::default();
        s.cpu.total_pct = 12.4;
        s.memory.used_pct = 40.0;
        assert_eq!(tray_tooltip(Some(&s), TempUnit::Celsius), "Performance — CPU 12% | RAM 40%");

        s.gpus.push(GpuSample { util_pct: 7.0, temp_c: Some(50.0), ..Default::default() });
        assert_eq!(
            tray_tooltip(Some(&s), TempUnit::Fahrenheit),
            "Performance — CPU 12% | RAM 40% | GPU 7% 122°F"
        );
    }
}
