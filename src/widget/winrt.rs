//! The part of `Microsoft.Windows.Widgets.Providers` that a widget provider needs.
//!
//! The ids and the order of the methods are those of `Microsoft.Windows.Widgets.winmd` in the Windows
//! App Runtime, and they never change. Methods that are not called here only keep the others in place.

use std::ffi::c_void;
use windows::core::{h, Error, Interface, Result, GUID, HSTRING};
use windows::Win32::Foundation::BOOL;
use windows::Win32::System::WinRT::RoGetActivationFactory;
use windows_core::{interface, IUnknown, IUnknown_Vtbl, OutRef, Ref, RuntimeName};

/// Creates the provider when Windows asks for one. (`windows` has this only for calling it, unless
/// its `implement` feature is on, which makes every build slower.)
#[interface("00000001-0000-0000-C000-000000000046")]
pub unsafe trait IClassFactory: IUnknown {
    pub fn create_instance(&self, outer: *mut c_void, iid: *const GUID, object: *mut *mut c_void) -> Result<()>;
    fn lock_server(&self, lock: BOOL) -> Result<()>;
}

/// `IInspectable`, the base of all WinRT interfaces. `#[interface]` cannot derive from the one in
/// `windows-core`.
#[interface("AF86E2E0-B12D-4C6A-9C5A-D7AA65101E90")]
pub unsafe trait IInspectableBase: IUnknown {
    fn iids(&self, count: *mut u32, iids: *mut *mut GUID) -> Result<()>;
    fn runtime_class_name(&self, name: OutRef<HSTRING>) -> Result<()>;
    fn trust_level(&self, level: *mut i32) -> Result<()>;
}

/// What Windows calls on this program.
#[interface("5C5774CC-72A0-452D-B9ED-075C0DD25EED")]
pub unsafe trait IWidgetProvider: IInspectableBase {
    pub fn create_widget(&self, context: Ref<IWidgetContext>) -> Result<()>;
    pub fn delete_widget(&self, id: Ref<HSTRING>, custom_state: Ref<HSTRING>) -> Result<()>;
    pub fn on_action_invoked(&self, args: Ref<IWidgetActionInvokedArgs>) -> Result<()>;
    fn on_widget_context_changed(&self, args: Ref<IInspectableBase>) -> Result<()>;
    pub fn activate(&self, context: Ref<IWidgetContext>) -> Result<()>;
    pub fn deactivate(&self, id: Ref<HSTRING>) -> Result<()>;
}

/// `IWidgetProvider` for `#[implement]`, with its name. Windows asks the provider for it to find out how
/// to call it from another process, and `#[interface]` leaves it empty.
#[derive(Clone)]
#[repr(transparent)]
pub struct NamedWidgetProvider(IWidgetProvider);

unsafe impl Interface for NamedWidgetProvider {
    type Vtable = <IWidgetProvider as Interface>::Vtable;
    const IID: GUID = IWidgetProvider::IID;
}

impl RuntimeName for NamedWidgetProvider {
    const NAME: &'static str = "Microsoft.Windows.Widgets.Providers.IWidgetProvider";
}

#[interface("903C518B-40BC-5BC6-88F7-AF9D81C0CDC1")]
pub unsafe trait IWidgetContext: IInspectableBase {
    pub fn id(&self, value: OutRef<HSTRING>) -> Result<()>;
}

#[interface("C593CC57-04B9-52CA-88AD-46FEA21EA340")]
pub unsafe trait IWidgetActionInvokedArgs: IInspectableBase {
    fn widget_context(&self, value: OutRef<IWidgetContext>) -> Result<()>;
    pub fn verb(&self, value: OutRef<HSTRING>) -> Result<()>;
}

/// What this program calls to change a widget.
#[interface("71CB10C0-671E-48E3-B995-207940397123")]
pub unsafe trait IWidgetManager: IInspectableBase {
    pub fn update_widget(&self, options: Ref<IWidgetUpdateRequestOptions>) -> Result<()>;
    pub fn get_widget_ids(&self, count: *mut u32, ids: *mut *mut HSTRING) -> Result<()>;
}

#[interface("7F233B06-28E5-5E2B-8C04-A4FA747C28C7")]
unsafe trait IWidgetManagerStatics: IInspectableBase {
    fn default(&self, manager: OutRef<IWidgetManager>) -> Result<()>;
}

/// A change to one widget. What is not set stays as it is.
#[interface("B09CA8F7-7424-5687-BAAF-7DD6FA639672")]
pub unsafe trait IWidgetUpdateRequestOptions: IInspectableBase {
    fn widget_id(&self, value: OutRef<HSTRING>) -> Result<()>;
    fn template(&self, value: OutRef<HSTRING>) -> Result<()>;
    pub fn set_template(&self, value: Ref<HSTRING>) -> Result<()>;
    fn data(&self, value: OutRef<HSTRING>) -> Result<()>;
    pub fn set_data(&self, value: Ref<HSTRING>) -> Result<()>;
}

#[interface("E0E00AF8-1D10-57A8-9419-3F568E854DAA")]
pub unsafe trait IWidgetUpdateRequestOptionsFactory: IInspectableBase {
    pub fn create(&self, widget_id: Ref<HSTRING>, options: OutRef<IWidgetUpdateRequestOptions>) -> Result<()>;
}

/// The connection to the Widgets service. It only works in a program that belongs to a package.
pub fn widget_manager() -> Result<IWidgetManager> {
    let class = h!("Microsoft.Windows.Widgets.Providers.WidgetManager");
    unsafe {
        let statics: IWidgetManagerStatics = RoGetActivationFactory(class)?;
        let mut manager = None;
        statics.default(&mut manager)?;
        manager.ok_or_else(Error::empty)
    }
}

pub fn update_options_factory() -> Result<IWidgetUpdateRequestOptionsFactory> {
    unsafe { RoGetActivationFactory(h!("Microsoft.Windows.Widgets.Providers.WidgetUpdateRequestOptions")) }
}
