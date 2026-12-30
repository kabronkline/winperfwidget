//! The widget for the Windows 11 Widgets board.
//!
//! Windows starts this program through COM when the widget is pinned or the board opens, and tells it
//! which widgets are on screen. Only then does it take readings: from the background process if that
//! runs, otherwise its own. It ends soon after the last widget has left the screen.

mod card;
mod winrt;

use crate::config::{app_data_dir, load_config_from, widget_added_path, AppConfig};
use crate::ipc::{ClientMsg, PipeClient, ServerMsg};
use crate::model::{DiskInventory, HistoryPoint, HistoryRange, TelemetrySample};
use crate::telemetry::inventory::refresh_free_space;
use crate::telemetry::TelemetryCollector;
use card::Point;
use std::ffi::c_void;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::{Duration, Instant};
use windows::core::{Error, Interface, Result, GUID, HSTRING};
use windows::Win32::Foundation::{BOOL, CLASS_E_NOAGGREGATION, E_POINTER};
use windows::Win32::System::Com::{
    CoInitializeEx, CoRegisterClassObject, CoRevokeClassObject, CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED,
    REGCLS_MULTIPLEUSE,
};
use windows_core::{implement, IUnknown, OutRef, Ref, RuntimeName};
use winrt::*;

/// The provider's class id. The package manifest in `scripts/build-msix.mjs` names the same one.
const CLASS_ID: GUID = GUID::from_u128(0xae4a6268_837a_40b9_8d79_82d8b69f0a56);

/// How long the program stays without a widget on screen, because the board is often opened again.
const LINGER: Duration = Duration::from_secs(60);

enum Event {
    /// A widget was pinned.
    Create(HSTRING),
    /// A widget is on screen.
    Show(HSTRING),
    /// A widget is off screen.
    Hide(HSTRING),
    Remove(HSTRING),
    /// A part of the widget was clicked. The card names the action.
    Action(HSTRING),
    /// The background process has sent something, or has ended.
    Pipe,
    /// Windows has taken or released the provider.
    References,
}

/// How many references Windows holds on this program. It has at least one while a widget is on screen.
static REFERENCES: AtomicUsize = AtomicUsize::new(0);

#[implement(IClassFactory)]
struct Factory(Sender<Event>);

impl IClassFactory_Impl for Factory_Impl {
    unsafe fn create_instance(&self, outer: *mut c_void, iid: *const GUID, object: *mut *mut c_void) -> Result<()> {
        if !outer.is_null() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let provider: IUnknown = Provider::new(self.0.clone()).into();
        provider.query(iid, object).ok()
    }

    unsafe fn lock_server(&self, lock: BOOL) -> Result<()> {
        if lock.as_bool() {
            REFERENCES.fetch_add(1, Ordering::SeqCst);
        } else {
            REFERENCES.fetch_sub(1, Ordering::SeqCst);
        }
        let _ = self.0.send(Event::References);
        Ok(())
    }
}

/// Receives the calls from Windows and only passes them on, because Windows waits for each to return.
#[implement(NamedWidgetProvider)]
struct Provider(Sender<Event>);

impl Provider {
    fn new(events: Sender<Event>) -> Self {
        REFERENCES.fetch_add(1, Ordering::SeqCst);
        let _ = events.send(Event::References);
        Self(events)
    }

    fn pass_on(&self, event: Event) -> Result<()> {
        let _ = self.0.send(event);
        Ok(())
    }
}

impl Drop for Provider {
    fn drop(&mut self) {
        REFERENCES.fetch_sub(1, Ordering::SeqCst);
        let _ = self.0.send(Event::References);
    }
}

unsafe fn widget_id(context: &Ref<IWidgetContext>) -> Result<HSTRING> {
    let mut id = HSTRING::new();
    context.ok()?.id(&mut id)?;
    Ok(id)
}

impl IWidgetProvider_Impl for Provider_Impl {
    unsafe fn create_widget(&self, context: Ref<IWidgetContext>) -> Result<()> {
        self.pass_on(Event::Create(widget_id(&context)?))
    }

    unsafe fn delete_widget(&self, id: Ref<HSTRING>, _custom_state: Ref<HSTRING>) -> Result<()> {
        self.pass_on(Event::Remove(id.clone()))
    }

    unsafe fn on_action_invoked(&self, args: Ref<IWidgetActionInvokedArgs>) -> Result<()> {
        let mut verb = HSTRING::new();
        args.ok()?.verb(&mut verb)?;
        self.pass_on(Event::Action(verb))
    }

    unsafe fn on_widget_context_changed(&self, _args: Ref<IInspectableBase>) -> Result<()> {
        // The board picks the parts for a new size by itself.
        Ok(())
    }

    unsafe fn activate(&self, context: Ref<IWidgetContext>) -> Result<()> {
        self.pass_on(Event::Show(widget_id(&context)?))
    }

    unsafe fn deactivate(&self, id: Ref<HSTRING>) -> Result<()> {
        self.pass_on(Event::Hide(id.clone()))
    }
}

impl IInspectableBase_Impl for Provider_Impl {
    unsafe fn iids(&self, count: *mut u32, iids: *mut *mut GUID) -> Result<()> {
        if count.is_null() || iids.is_null() {
            return Err(E_POINTER.into());
        }
        *count = 0;
        *iids = std::ptr::null_mut();
        Ok(())
    }

    unsafe fn runtime_class_name(&self, name: OutRef<HSTRING>) -> Result<()> {
        name.write(NamedWidgetProvider::NAME.into())
    }

    unsafe fn trust_level(&self, level: *mut i32) -> Result<()> {
        if level.is_null() {
            return Err(E_POINTER.into());
        }
        *level = 0; // BaseTrust
        Ok(())
    }
}

/// Where the readings come from.
enum Source {
    /// The background process. The charts wait for its history of the last minute.
    App { client: PipeClient, has_history: bool },
    /// This program itself, while the background process does not run.
    Own { collector: Box<TelemetryCollector>, next: Instant },
}

struct Widget {
    id: HSTRING,
    on_screen: bool,
    /// The board keeps the template of a widget, so each needs it only once.
    has_template: bool,
}

struct Engine {
    events: Sender<Event>,
    /// Gone when the Widgets service has ended. Then the next update gets a new one.
    manager: Option<IWidgetManager>,
    widgets: Vec<Widget>,
    source: Option<Source>,
    config: AppConfig,
    disks: Vec<DiskInventory>,
    latest: Option<Box<TelemetrySample>>,
    history: Vec<Point>,
    paused: bool,
}

pub fn run() {
    let (events, queue) = mpsc::channel();
    let factory: IUnknown = Factory(events.clone()).into();
    let class = unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
            return;
        }
        CoRegisterClassObject(&CLASS_ID, &factory, CLSCTX_LOCAL_SERVER, REGCLS_MULTIPLEUSE)
    };
    let Ok(class) = class else { return };
    let mut engine = Engine::new(events);
    engine.run(&queue);
    unsafe {
        let _ = CoRevokeClassObject(class);
    }
    // From here on Windows starts a new process, but it may have come back to this one just before.
    while let Ok(event) = queue.try_recv() {
        engine.handle(event);
        engine.run(&queue);
    }
}

/// Finds out whether the widget is on the board, for the tip in the dashboard on how to add it.
pub fn check() {
    let (mut count, mut ids) = (0, std::ptr::null_mut());
    // The list of ids is not freed, because the program ends here.
    let found = unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).is_ok()
            && widget_manager().and_then(|m| m.get_widget_ids(&mut count, &mut ids)).is_ok()
    };
    if found && count > 0 {
        mark_as_added();
    }
}

fn mark_as_added() {
    let dir = app_data_dir();
    let mark = widget_added_path(&dir);
    if !mark.exists() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(mark, "");
    }
}

impl Engine {
    fn new(events: Sender<Event>) -> Self {
        Self {
            events,
            manager: None,
            widgets: Vec::new(),
            source: None,
            config: load_config_from(&app_data_dir()),
            disks: Vec::new(),
            latest: None,
            history: Vec::new(),
            paused: false,
        }
    }

    /// Returns when no widget has been on screen for a while. Windows holds on to the program for longer,
    /// but it starts a new one when it needs it.
    fn run(&mut self, queue: &Receiver<Event>) {
        let mut idle_since = Instant::now();
        loop {
            let wake_at = match &self.source {
                None => Some(idle_since + LINGER),
                Some(Source::Own { next, .. }) => Some(*next),
                Some(Source::App { .. }) => None,
            };
            let event = match wake_at {
                Some(at) => queue.recv_timeout(at.saturating_duration_since(Instant::now())),
                None => queue.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match event {
                Ok(event) => {
                    self.handle(event);
                    idle_since = Instant::now();
                }
                Err(RecvTimeoutError::Timeout) if self.source.is_some() => self.sample(),
                Err(_) => return,
            }
        }
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Create(id) => {
                mark_as_added();
                let at = self.widget(id);
                self.update(at);
            }
            Event::Show(id) => {
                mark_as_added();
                let at = self.widget(id);
                self.widgets[at].on_screen = true;
                if self.source.is_none() {
                    self.start_source();
                } else {
                    self.update(at);
                }
            }
            Event::Hide(id) => {
                let at = self.widget(id);
                self.widgets[at].on_screen = false;
                self.stop_source_if_unused();
            }
            Event::Remove(id) => {
                self.widgets.retain(|w| w.id != id);
                self.stop_source_if_unused();
            }
            Event::Action(action) => {
                let action = action.to_string_lossy();
                if action.starts_with("winperfwidget://") {
                    open_app(&action);
                } else if let Some(Source::App { client, .. }) = &self.source {
                    client.send(ClientMsg::SetPaused(false));
                }
            }
            Event::Pipe => self.read_pipe(),
            Event::References => {
                // Nothing is on screen then, even if Windows could not say so because it crashed.
                if REFERENCES.load(Ordering::SeqCst) == 0 {
                    self.widgets.clear();
                    self.stop_source_if_unused();
                }
            }
        }
    }

    /// The position of a widget in the list. Windows does not announce again the ones that were pinned
    /// before this program started, so an unknown widget is a new entry.
    fn widget(&mut self, id: HSTRING) -> usize {
        self.widgets.iter().position(|w| w.id == id).unwrap_or_else(|| {
            self.widgets.push(Widget { id, on_screen: false, has_template: false });
            self.widgets.len() - 1
        })
    }

    fn start_source(&mut self) {
        // The background process answers at once if it runs. Two attempts cover the moment in which it
        // gets ready for its next client.
        if let Ok(client) = PipeClient::connect("widget", 2) {
            let events = self.events.clone();
            client.set_waker(move || {
                let _ = events.send(Event::Pipe);
            });
            client.send(ClientMsg::QueryHistory { req_id: 0, range: HistoryRange::M1, from_ts: None, to_ts: None });
            self.source = Some(Source::App { client, has_history: false });
            return;
        }
        self.config = load_config_from(&app_data_dir());
        self.paused = false;
        let collector = Box::new(TelemetryCollector::new(self.config.telemetry.always_on_nvml));
        self.disks.clone_from(&collector.inventory().disks);
        // Rates are the difference between two readings, so the first one has to wait a little.
        self.source = Some(Source::Own { collector, next: Instant::now() + Duration::from_millis(250) });
    }

    fn stop_source_if_unused(&mut self) {
        if self.widgets.iter().any(|w| w.on_screen) {
            return;
        }
        if let Some(Source::App { client, .. }) = self.source.take() {
            client.close();
        }
    }

    fn sample(&mut self) {
        let Some(Source::Own { collector, next }) = &mut self.source else { return };
        *next = Instant::now() + Duration::from_millis(self.config.telemetry.poll_interval_ms.max(250).into());
        let sample = collector.sample(true, |_| false);
        self.add(Box::new(sample));
        self.update_all();
    }

    fn add(&mut self, sample: Box<TelemetrySample>) {
        self.history.push(Point::from(&HistoryPoint::from_sample(&sample)));
        let now = sample.ts;
        self.history.retain(|p| p.ts <= now && now - p.ts <= card::WINDOW_MS);
        self.latest = Some(sample);
    }

    fn read_pipe(&mut self) {
        let mut changed = false;
        loop {
            let Some(Source::App { client, has_history }) = &mut self.source else { return };
            match client.try_recv() {
                Ok(ServerMsg::Init { inventory, config, latest, paused, .. }) => {
                    // The background process has read the free space when it started.
                    self.disks = inventory.disks;
                    refresh_free_space(&mut self.disks);
                    self.config = *config;
                    self.latest = latest.or(self.latest.take());
                    self.paused = paused;
                }
                Ok(ServerMsg::HistoryResult { result, .. }) => {
                    *has_history = true;
                    self.history = result.points.iter().map(Point::from).collect();
                    // Otherwise the first sample is not far. It has the list of processes, which would
                    // be empty until then, so the board keeps showing the last card for that long.
                    changed |= self.paused;
                }
                Ok(ServerMsg::Sample(sample)) => {
                    let ready = *has_history;
                    self.add(sample);
                    changed |= ready;
                }
                Ok(ServerMsg::ConfigUpdated(config)) => {
                    self.config = *config;
                    changed = true;
                }
                Ok(ServerMsg::PausedChanged(paused)) => {
                    self.paused = paused;
                    changed = true;
                }
                Ok(_) => {}
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    // The background process has ended while a widget is on screen.
                    self.start_source();
                    return;
                }
            }
        }
        if changed {
            self.update_all();
        }
    }

    fn update_all(&mut self) {
        for at in 0..self.widgets.len() {
            if self.widgets[at].on_screen {
                self.update(at);
            }
        }
    }

    fn update(&mut self, at: usize) {
        let data = card::data(&self.config, &self.disks, self.latest.as_deref(), &self.history, self.paused);
        let widget = &mut self.widgets[at];
        let template = (!widget.has_template).then_some(card::TEMPLATE);
        if self.manager.is_none() {
            self.manager = widget_manager().ok();
        }
        let sent = self.manager.as_ref().is_some_and(|m| send(m, &widget.id, template, &data).is_ok());
        widget.has_template |= sent;
        if !sent {
            self.manager = None;
        }
    }
}

/// Opens a page of the app, in the copy that runs already if there is one.
///
/// The card could name the page as a link, but then Windows asks before each opening whether the user
/// meant to switch apps.
fn open_app(link: &str) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = Command::new(exe.with_file_name("winperf.exe")).arg(link).spawn();
    }
}

fn send(manager: &IWidgetManager, id: &HSTRING, template: Option<&str>, data: &str) -> Result<()> {
    unsafe {
        let mut options = None;
        update_options_factory()?.create(id, &mut options)?;
        let options = options.ok_or_else(Error::empty)?;
        if let Some(template) = template {
            options.set_template(&HSTRING::from(template))?;
        }
        options.set_data(&HSTRING::from(data))?;
        manager.update_widget(&options)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_core::IInspectable;

    /// Stands in for the objects that Windows passes to the provider.
    #[implement(IWidgetContext, IWidgetActionInvokedArgs)]
    struct FromWindows;

    impl IInspectableBase_Impl for FromWindows_Impl {
        unsafe fn iids(&self, _: *mut u32, _: *mut *mut GUID) -> Result<()> {
            unimplemented!()
        }
        unsafe fn runtime_class_name(&self, _: OutRef<HSTRING>) -> Result<()> {
            unimplemented!()
        }
        unsafe fn trust_level(&self, _: *mut i32) -> Result<()> {
            unimplemented!()
        }
    }

    impl IWidgetContext_Impl for FromWindows_Impl {
        unsafe fn id(&self, value: OutRef<HSTRING>) -> Result<()> {
            value.write("w1".into())
        }
    }

    impl IWidgetActionInvokedArgs_Impl for FromWindows_Impl {
        unsafe fn widget_context(&self, _: OutRef<IWidgetContext>) -> Result<()> {
            unimplemented!()
        }
        unsafe fn verb(&self, value: OutRef<HSTRING>) -> Result<()> {
            value.write("resume".into())
        }
    }

    #[test]
    fn test_provider_passes_on_what_windows_calls() {
        let (events, queue) = mpsc::channel();
        let factory: IClassFactory = Factory(events).into();
        let mut provider = std::ptr::null_mut();
        let provider = unsafe {
            factory.create_instance(std::ptr::null_mut(), &IWidgetProvider::IID, &mut provider).unwrap();
            IWidgetProvider::from_raw(provider)
        };
        assert_eq!(REFERENCES.load(Ordering::SeqCst), 1);
        // Without the name Windows cannot call the provider, and the board says it cannot add the widget.
        let name = provider.cast::<IInspectable>().unwrap().GetRuntimeClassName().unwrap();
        assert_eq!(name, "Microsoft.Windows.Widgets.Providers.IWidgetProvider");
        let context: IWidgetContext = FromWindows.into();
        let args: IWidgetActionInvokedArgs = FromWindows.into();
        let id = HSTRING::from("w1");
        unsafe {
            provider.create_widget(&context).unwrap();
            provider.activate(&context).unwrap();
            provider.on_action_invoked(&args).unwrap();
            provider.deactivate(&id).unwrap();
            provider.delete_widget(&id, &HSTRING::new()).unwrap();
            assert!(provider.activate(None).is_err(), "a missing context must not end the program");
        }
        drop(provider);
        assert_eq!(REFERENCES.load(Ordering::SeqCst), 0);

        let calls: Vec<String> = queue
            .try_iter()
            .map(|event| match event {
                Event::Create(id) => format!("create {id}"),
                Event::Show(id) => format!("show {id}"),
                Event::Hide(id) => format!("hide {id}"),
                Event::Remove(id) => format!("remove {id}"),
                Event::Action(verb) => format!("action {verb}"),
                Event::References => "references".into(),
                Event::Pipe => "pipe".into(),
            })
            .collect();
        assert_eq!(calls, ["references", "create w1", "show w1", "action resume", "hide w1", "remove w1", "references"]);
    }

    #[test]
    fn test_package_names_this_class() {
        assert!(include_str!("../../scripts/build-msix.mjs").contains(&format!("'{CLASS_ID:?}'")));
    }
}
