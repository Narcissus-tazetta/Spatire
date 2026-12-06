//! Private SkyLight / HIServices functions, resolved at run time so a symbol Apple removes shows up
//! as "unavailable" instead of failing to launch.

use std::ffi::{CStr, c_void};
use std::sync::OnceLock;

use objc2_application_services::AXUIElement;
use objc2_core_foundation::{CFArray, CFData, CFString};

pub type ConnectionId = i32;
pub type SpaceId = u64;

type MainConnectionId = unsafe extern "C" fn() -> ConnectionId;
type CopyManagedDisplaySpaces = unsafe extern "C" fn(ConnectionId) -> *const CFArray;
type CopySpacesForWindows =
    unsafe extern "C" fn(ConnectionId, i32, *const CFArray) -> *const CFArray;
type ManagedDisplayGetCurrentSpace = unsafe extern "C" fn(ConnectionId, *const CFString) -> SpaceId;
type ManagedDisplaySetCurrentSpace = unsafe extern "C" fn(ConnectionId, *const CFString, SpaceId);
type SpaceGetType = unsafe extern "C" fn(ConnectionId, SpaceId) -> i32;
type MoveWindowsToManagedSpace = unsafe extern "C" fn(ConnectionId, *const CFArray, SpaceId);
type SpaceSetCompatId = unsafe extern "C" fn(ConnectionId, SpaceId, i32) -> i32;
type SetWindowListWorkspace = unsafe extern "C" fn(ConnectionId, *const u32, i32, i32) -> i32;
type CopyManagedDisplayForSpace = unsafe extern "C" fn(ConnectionId, SpaceId) -> *const CFString;
// The modifier out-parameter is declared as a 64-bit slot: headers disagree on whether it is
// 32 or 64 bits wide, and a zeroed 64-bit slot reads correctly either way on little-endian.
type GetSymbolicHotKeyValue = unsafe extern "C" fn(i32, *mut u16, *mut u16, *mut u64) -> i32;
type IsSymbolicHotKeyEnabled = unsafe extern "C" fn(i32) -> bool;
type SetSymbolicHotKeyEnabled = unsafe extern "C" fn(i32, bool) -> i32;
type AxGetWindow = unsafe extern "C" fn(*const AXUIElement, *mut u32) -> i32;
type AxCreateWithRemoteToken = unsafe extern "C" fn(*const CFData) -> *const AXUIElement;
type CoreDockSendNotification = unsafe extern "C" fn(*const CFString, *mut c_void) -> i32;
// Signatures as yabai declares them (src/misc/extern.h).
type WindowQueryWindows = unsafe extern "C" fn(ConnectionId, *const CFArray, i32) -> *const c_void;
type WindowQueryResultCopyWindows = unsafe extern "C" fn(*const c_void) -> *const c_void;
type WindowIteratorAdvance = unsafe extern "C" fn(*const c_void) -> bool;
type WindowIteratorGetWindowId = unsafe extern "C" fn(*const c_void) -> u32;
type WindowIteratorGetU64 = unsafe extern "C" fn(*const c_void) -> u64;

pub struct Private {
    pub main_connection_id: Option<MainConnectionId>,
    pub copy_managed_display_spaces: Option<CopyManagedDisplaySpaces>,
    pub copy_spaces_for_windows: Option<CopySpacesForWindows>,
    pub managed_display_get_current_space: Option<ManagedDisplayGetCurrentSpace>,
    pub managed_display_set_current_space: Option<ManagedDisplaySetCurrentSpace>,
    pub space_get_type: Option<SpaceGetType>,
    pub move_windows_to_managed_space: Option<MoveWindowsToManagedSpace>,
    pub space_set_compat_id: Option<SpaceSetCompatId>,
    pub set_window_list_workspace: Option<SetWindowListWorkspace>,
    pub copy_managed_display_for_space: Option<CopyManagedDisplayForSpace>,
    pub get_symbolic_hot_key_value: Option<GetSymbolicHotKeyValue>,
    pub is_symbolic_hot_key_enabled: Option<IsSymbolicHotKeyEnabled>,
    pub set_symbolic_hot_key_enabled: Option<SetSymbolicHotKeyEnabled>,
    pub ax_get_window: Option<AxGetWindow>,
    pub ax_create_with_remote_token: Option<AxCreateWithRemoteToken>,
    pub core_dock_send_notification: Option<CoreDockSendNotification>,
    pub window_query_windows: Option<WindowQueryWindows>,
    pub window_query_result_copy_windows: Option<WindowQueryResultCopyWindows>,
    pub window_iterator_advance: Option<WindowIteratorAdvance>,
    pub window_iterator_get_window_id: Option<WindowIteratorGetWindowId>,
    pub window_iterator_get_tags: Option<WindowIteratorGetU64>,
    pub window_iterator_get_attributes: Option<WindowIteratorGetU64>,
}

const SKYLIGHT: &CStr = c"/System/Library/PrivateFrameworks/SkyLight.framework/Versions/A/SkyLight";
const APPLICATION_SERVICES: &CStr =
    c"/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices";

pub fn symbol<F: Copy>(name: &CStr) -> Option<F> {
    const { assert!(size_of::<F>() == size_of::<*mut c_void>()) };
    let ptr = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    if ptr.is_null() {
        None
    } else {
        // SAFETY: F is a function pointer type matching the symbol's C signature.
        Some(unsafe { std::mem::transmute_copy::<*mut c_void, F>(&ptr) })
    }
}

/// Some names exist under both the SLS (SkyLight) and the older CGS (CoreGraphics re-export)
/// prefix; either works, SLS is preferred.
fn either<F: Copy>(sls: &CStr, cgs: &CStr) -> Option<F> {
    symbol(sls).or_else(|| symbol(cgs))
}

pub fn private() -> &'static Private {
    static PRIVATE: OnceLock<Private> = OnceLock::new();
    PRIVATE.get_or_init(|| {
        for path in [SKYLIGHT, APPLICATION_SERVICES] {
            // The handle is intentionally never closed: the frameworks stay loaded for the
            // process lifetime anyway.
            unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_LAZY) };
        }
        Private {
            main_connection_id: either(c"SLSMainConnectionID", c"CGSMainConnectionID"),
            copy_managed_display_spaces: either(
                c"SLSCopyManagedDisplaySpaces",
                c"CGSCopyManagedDisplaySpaces",
            ),
            copy_spaces_for_windows: either(c"SLSCopySpacesForWindows", c"CGSCopySpacesForWindows"),
            managed_display_get_current_space: either(
                c"SLSManagedDisplayGetCurrentSpace",
                c"CGSManagedDisplayGetCurrentSpace",
            ),
            managed_display_set_current_space: either(
                c"SLSManagedDisplaySetCurrentSpace",
                c"CGSManagedDisplaySetCurrentSpace",
            ),
            space_get_type: either(c"SLSSpaceGetType", c"CGSSpaceGetType"),
            move_windows_to_managed_space: either(
                c"SLSMoveWindowsToManagedSpace",
                c"CGSMoveWindowsToManagedSpace",
            ),
            space_set_compat_id: either(c"SLSSpaceSetCompatID", c"CGSSpaceSetCompatID"),
            set_window_list_workspace: either(
                c"SLSSetWindowListWorkspace",
                c"CGSSetWindowListWorkspace",
            ),
            copy_managed_display_for_space: either(
                c"SLSCopyManagedDisplayForSpace",
                c"CGSCopyManagedDisplayForSpace",
            ),
            get_symbolic_hot_key_value: symbol(c"CGSGetSymbolicHotKeyValue"),
            is_symbolic_hot_key_enabled: symbol(c"CGSIsSymbolicHotKeyEnabled"),
            set_symbolic_hot_key_enabled: symbol(c"CGSSetSymbolicHotKeyEnabled"),
            ax_get_window: symbol(c"_AXUIElementGetWindow"),
            ax_create_with_remote_token: symbol(c"_AXUIElementCreateWithRemoteToken"),
            core_dock_send_notification: symbol(c"CoreDockSendNotification"),
            window_query_windows: symbol(c"SLSWindowQueryWindows"),
            window_query_result_copy_windows: symbol(c"SLSWindowQueryResultCopyWindows"),
            window_iterator_advance: symbol(c"SLSWindowIteratorAdvance"),
            window_iterator_get_window_id: symbol(c"SLSWindowIteratorGetWindowID"),
            window_iterator_get_tags: symbol(c"SLSWindowIteratorGetTags"),
            window_iterator_get_attributes: symbol(c"SLSWindowIteratorGetAttributes"),
        }
    })
}

impl Private {
    pub fn availability(&self) -> Vec<(&'static str, bool)> {
        vec![
            ("MainConnectionID", self.main_connection_id.is_some()),
            (
                "CopyManagedDisplaySpaces",
                self.copy_managed_display_spaces.is_some(),
            ),
            (
                "CopySpacesForWindows",
                self.copy_spaces_for_windows.is_some(),
            ),
            (
                "ManagedDisplayGetCurrentSpace",
                self.managed_display_get_current_space.is_some(),
            ),
            (
                "ManagedDisplaySetCurrentSpace",
                self.managed_display_set_current_space.is_some(),
            ),
            ("SpaceGetType", self.space_get_type.is_some()),
            (
                "MoveWindowsToManagedSpace",
                self.move_windows_to_managed_space.is_some(),
            ),
            ("SpaceSetCompatID", self.space_set_compat_id.is_some()),
            (
                "SetWindowListWorkspace",
                self.set_window_list_workspace.is_some(),
            ),
            (
                "CopyManagedDisplayForSpace",
                self.copy_managed_display_for_space.is_some(),
            ),
            (
                "CGSGetSymbolicHotKeyValue",
                self.get_symbolic_hot_key_value.is_some(),
            ),
            (
                "CGSIsSymbolicHotKeyEnabled",
                self.is_symbolic_hot_key_enabled.is_some(),
            ),
            (
                "CGSSetSymbolicHotKeyEnabled",
                self.set_symbolic_hot_key_enabled.is_some(),
            ),
            ("_AXUIElementGetWindow", self.ax_get_window.is_some()),
            (
                "_AXUIElementCreateWithRemoteToken",
                self.ax_create_with_remote_token.is_some(),
            ),
            (
                "CoreDockSendNotification",
                self.core_dock_send_notification.is_some(),
            ),
            ("WindowQueryWindows", self.window_query_windows.is_some()),
            (
                "WindowQueryResultCopyWindows",
                self.window_query_result_copy_windows.is_some(),
            ),
            (
                "WindowIteratorAdvance",
                self.window_iterator_advance.is_some(),
            ),
            (
                "WindowIteratorGetWindowID",
                self.window_iterator_get_window_id.is_some(),
            ),
            (
                "WindowIteratorGetTags",
                self.window_iterator_get_tags.is_some(),
            ),
            (
                "WindowIteratorGetAttributes",
                self.window_iterator_get_attributes.is_some(),
            ),
        ]
    }

    /// Functions saving and restoring cannot do without; the rest degrade on their own.
    pub fn missing_required(&self) -> Vec<&'static str> {
        [
            ("SLSMainConnectionID", self.main_connection_id.is_some()),
            (
                "SLSCopyManagedDisplaySpaces",
                self.copy_managed_display_spaces.is_some(),
            ),
            (
                "SLSCopySpacesForWindows",
                self.copy_spaces_for_windows.is_some(),
            ),
        ]
        .into_iter()
        .filter(|(_, present)| !present)
        .map(|(name, _)| name)
        .collect()
    }

    /// The window server connection of this process. Required by every SkyLight call.
    pub fn connection(&self) -> ConnectionId {
        let f = self
            .main_connection_id
            .expect("SLSMainConnectionID is missing");
        unsafe { f() }
    }
}
