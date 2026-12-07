use std::collections::HashSet;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Once;
use std::time::{Duration, Instant};

use objc2_application_services::{AXError, AXIsProcessTrusted, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFData, CFRetained, CFString, CFType, CGPoint, CGRect, CGSize,
};

use super::private::private;

pub fn is_trusted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

#[derive(Debug, Clone)]
pub struct AxWindow {
    pub element: CFRetained<AXUIElement>,
    pub window_id: Option<u32>,
    pub title: Option<String>,
    pub role: Option<String>,
    pub subrole: Option<String>,
    pub frame: Option<CGRect>,
    pub minimized: Option<bool>,
}

/// Caps how long any AX call waits for an app to answer. Set on the system-wide element it
/// covers every element, including those built from remote tokens; a hung app would otherwise
/// block each call for the default six seconds.
fn limit_message_waits() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let system = unsafe { AXUIElement::new_system_wide() };
        unsafe { system.set_messaging_timeout(1.0) };
    });
}

pub fn application(pid: i32) -> CFRetained<AXUIElement> {
    limit_message_waits();
    unsafe { AXUIElement::new_application(pid) }
}

pub fn attribute(element: &AXUIElement, name: &str) -> Result<CFRetained<CFType>, AXError> {
    let name = CFString::from_str(name);
    let mut value: *const CFType = std::ptr::null();
    let err = unsafe { element.copy_attribute_value(&name, NonNull::from(&mut value)) };
    if err != AXError::Success {
        return Err(err);
    }
    match NonNull::new(value.cast_mut()) {
        Some(ptr) => Ok(unsafe { CFRetained::from_raw(ptr) }),
        None => Err(AXError::NoValue),
    }
}

pub fn string_attribute(element: &AXUIElement, name: &str) -> Option<String> {
    attribute(element, name)
        .ok()?
        .downcast::<CFString>()
        .ok()
        .map(|s| s.to_string())
}

pub fn bool_attribute(element: &AXUIElement, name: &str) -> Option<bool> {
    attribute(element, name)
        .ok()?
        .downcast::<CFBoolean>()
        .ok()
        .map(|b| b.as_bool())
}

pub fn elements_attribute(element: &AXUIElement, name: &str) -> Vec<CFRetained<AXUIElement>> {
    let Ok(value) = attribute(element, name) else {
        return Vec::new();
    };
    let Ok(array) = value.downcast::<CFArray>() else {
        return Vec::new();
    };
    // SAFETY: CFArray elements are always CF objects.
    let array: &CFArray<CFType> = unsafe { array.cast_unchecked() };
    array
        .iter()
        .filter_map(|v| v.downcast::<AXUIElement>().ok())
        .collect()
}

fn ax_value<T: Default>(element: &AXUIElement, name: &str, kind: AXValueType) -> Option<T> {
    let value = attribute(element, name).ok()?.downcast::<AXValue>().ok()?;
    let mut out = T::default();
    let ok = unsafe { value.value(kind, NonNull::from(&mut out).cast::<c_void>()) };
    ok.then_some(out)
}

pub fn frame(element: &AXUIElement) -> Option<CGRect> {
    let origin: CGPoint = ax_value(element, "AXPosition", AXValueType::CGPoint)?;
    let size: CGSize = ax_value(element, "AXSize", AXValueType::CGSize)?;
    Some(CGRect { origin, size })
}

pub fn set_position(element: &AXUIElement, point: CGPoint) -> AXError {
    let mut point = point;
    let value = unsafe {
        AXValue::new(
            AXValueType::CGPoint,
            NonNull::from(&mut point).cast::<c_void>(),
        )
    }
    .expect("AXValueCreate does not fail for a CGPoint");
    let name = CFString::from_str("AXPosition");
    unsafe { element.set_attribute_value(&name, &value) }
}

pub fn set_size(element: &AXUIElement, size: CGSize) -> AXError {
    let mut size = size;
    let value = unsafe {
        AXValue::new(
            AXValueType::CGSize,
            NonNull::from(&mut size).cast::<c_void>(),
        )
    }
    .expect("AXValueCreate does not fail for a CGSize");
    let name = CFString::from_str("AXSize");
    unsafe { element.set_attribute_value(&name, &value) }
}

pub fn perform(element: &AXUIElement, action: &str) -> AXError {
    let action = CFString::from_str(action);
    unsafe { element.perform_action(&action) }
}

pub fn window_id(element: &AXUIElement) -> Option<u32> {
    let f = private().ax_get_window?;
    let mut id = 0u32;
    let err = unsafe { f(element, &mut id) };
    (err == 0 && id != 0).then_some(id)
}

pub fn describe(element: CFRetained<AXUIElement>) -> AxWindow {
    AxWindow {
        window_id: window_id(&element),
        title: string_attribute(&element, "AXTitle"),
        role: string_attribute(&element, "AXRole"),
        subrole: string_attribute(&element, "AXSubrole"),
        frame: frame(&element),
        minimized: bool_attribute(&element, "AXMinimized"),
        element,
    }
}

/// Windows the app reports through kAXWindowsAttribute. Apps only list windows on the current
/// Space here (reported by SpaceNamer and ShiftPlus; Phase 1 measures it on this machine).
pub fn windows(pid: i32) -> Vec<AxWindow> {
    elements_attribute(&application(pid), "AXWindows")
        .into_iter()
        .map(describe)
        .collect()
}

pub struct RemoteScan {
    pub windows: Vec<AxWindow>,
    /// False when the app answered too slowly and the scan stopped early.
    pub complete: bool,
}

/// How long one app's scan may take; a responsive app takes about 20 ms for 1000 ids and 1.4 to
/// 2.3 s for 50000 (measured on macOS 27.2).
const SCAN_DEADLINE: Duration = Duration::from_secs(2);

/// Element ids every scan covers.
pub const BASE_ELEMENT_ID: u64 = 1000;
/// How far a scan goes on while a window it looks for is still missing: well past the highest id
/// measured in the long-running apps of the machine it was built on (468), and about 1 s of
/// scanning on macOS 27.2.
pub const MAX_ELEMENT_ID: u64 = 30_000;

/// Windows found by building AX elements from remote tokens (pid, 0, 'coco', element id), the
/// technique alt-tab-macos uses to reach windows on other Spaces.
///
/// Measured on macOS 27.2: an app numbers elements in order as accessibility first touches them
/// and never reuses a number, so a window opened after an app has been driven through
/// accessibility for long gets a large id (TextEdit passed 1000 after 45 windows were opened,
/// read and closed). Every scan covers ids below `base`; it goes on up to `max` only while a
/// window in `wanted` is still missing.
pub fn windows_by_remote_token(pid: i32, base: u64, max: u64, wanted: &[u32]) -> RemoteScan {
    let Some(create) = private().ax_create_with_remote_token else {
        return RemoteScan {
            windows: Vec::new(),
            complete: false,
        };
    };
    // Measured on macOS 27.2: until someone reads an app's AXWindows, it answers no remote-token
    // element and every scan comes back empty (reading AXRole is not enough).
    let _ = attribute(&application(pid), "AXWindows");
    let started = Instant::now();
    let mut token = [0u8; 20];
    token[0..4].copy_from_slice(&pid.to_ne_bytes());
    token[4..8].copy_from_slice(&0i32.to_ne_bytes());
    token[8..12].copy_from_slice(&0x636f_636fi32.to_ne_bytes());
    let mut found = Vec::new();
    let mut missing: HashSet<u32> = wanted.iter().copied().collect();
    for element_id in 0..max {
        if element_id >= base && missing.is_empty() {
            break;
        }
        if started.elapsed() > SCAN_DEADLINE {
            return RemoteScan {
                windows: found,
                complete: false,
            };
        }
        token[12..20].copy_from_slice(&element_id.to_ne_bytes());
        let data = CFData::from_bytes(&token);
        let ptr = unsafe { create(&*data) };
        let Some(ptr) = NonNull::new(ptr.cast_mut()) else {
            continue;
        };
        let element: CFRetained<AXUIElement> = unsafe { CFRetained::from_raw(ptr) };
        if string_attribute(&element, "AXRole").as_deref() == Some("AXWindow") {
            let window = describe(element);
            if let Some(id) = window.window_id {
                missing.remove(&id);
            }
            found.push(window);
        }
    }
    RemoteScan {
        windows: found,
        complete: true,
    }
}

pub fn set_bool(element: &AXUIElement, name: &str, value: bool) -> AXError {
    let name = CFString::from_str(name);
    unsafe { element.set_attribute_value(&name, CFBoolean::new(value)) }
}

/// Brings the window to the front of its app and the app to the front, as a click would.
pub fn raise(pid: i32, window: &AXUIElement) -> AXError {
    let err = set_bool(&application(pid), "AXFrontmost", true);
    if err != AXError::Success {
        return err;
    }
    match perform(window, "AXRaise") {
        AXError::Success => AXError::Success,
        // Measured: Calculator lists AXRaise but always answers -25205 to it, while setting
        // AXMain brings its window to the front of the app.
        raise_err => match set_bool(window, "AXMain", true) {
            AXError::Success => AXError::Success,
            _ => raise_err,
        },
    }
}

/// The frontmost accessibility element under a screen point (top-left origin, points).
pub fn element_at(x: f64, y: f64) -> Option<CFRetained<AXUIElement>> {
    let system = unsafe { AXUIElement::new_system_wide() };
    let mut out: *const AXUIElement = std::ptr::null();
    let err =
        unsafe { system.copy_element_at_position(x as f32, y as f32, NonNull::from(&mut out)) };
    if err != AXError::Success {
        return None;
    }
    NonNull::new(out.cast_mut()).map(|ptr| unsafe { CFRetained::from_raw(ptr) })
}

/// A point in the window's title bar that starts a window drag when pressed: one where the
/// hit-tested element is the window itself or its empty toolbar, not a button or the title text
/// (which opens a rename popover in document apps). Scans left to right so a window covered on
/// its right side by another one still yields a point.
///
/// `web_title_bar` also accepts the web area and groups an Electron app draws its title bar with
/// (measured on macOS 27.2: Discord and Antigravity drag from there). Other apps keep the strict
/// roles: in Chrome the same roles cover the tab strip, where a press drags a tab instead.
pub fn drag_handle(window_id: u32, frame: CGRect, web_title_bar: bool) -> Option<CGPoint> {
    let y = frame.origin.y + 10.0;
    let mut x = frame.origin.x + 76.0;
    while x < frame.origin.x + frame.size.width - 10.0 {
        if let Some(hit) = element_at(x, y) {
            let role = string_attribute(&hit, "AXRole");
            let owner = if role.as_deref() == Some("AXWindow") {
                Some(hit.clone())
            } else {
                attribute(&hit, "AXWindow")
                    .ok()
                    .and_then(|w| w.downcast::<AXUIElement>().ok())
            };
            let draggable = match role.as_deref() {
                Some("AXWindow" | "AXToolbar") => true,
                Some("AXWebArea" | "AXGroup") => web_title_bar,
                _ => false,
            };
            if draggable && owner.and_then(|w| window_id_of(&w)) == Some(window_id) {
                return Some(CGPoint { x, y });
            }
        }
        x += 12.0;
    }
    None
}

fn window_id_of(element: &AXUIElement) -> Option<u32> {
    window_id(element)
}

pub fn action_names(element: &AXUIElement) -> Vec<String> {
    let mut names: *const CFArray = std::ptr::null();
    let err = unsafe { element.copy_action_names(NonNull::from(&mut names)) };
    let Some(ptr) = NonNull::new(names.cast_mut()) else {
        return Vec::new();
    };
    let array: CFRetained<CFArray> = unsafe { CFRetained::from_raw(ptr) };
    if err != AXError::Success {
        return Vec::new();
    }
    // SAFETY: action names are CFStrings.
    let array: &CFArray<CFString> = unsafe { array.cast_unchecked() };
    array.iter().map(|s| s.to_string()).collect()
}

pub fn attribute_names(element: &AXUIElement) -> Vec<String> {
    let mut names: *const CFArray = std::ptr::null();
    let err = unsafe { element.copy_attribute_names(NonNull::from(&mut names)) };
    let Some(ptr) = NonNull::new(names.cast_mut()) else {
        return Vec::new();
    };
    let array: CFRetained<CFArray> = unsafe { CFRetained::from_raw(ptr) };
    if err != AXError::Success {
        return Vec::new();
    }
    // SAFETY: attribute names are CFStrings.
    let array: &CFArray<CFString> = unsafe { array.cast_unchecked() };
    array.iter().map(|s| s.to_string()).collect()
}
