//! Writes to the Spaces state: switching the visible Space, moving windows between Spaces and
//! adding desktops.

use std::ffi::CStr;
use std::sync::OnceLock;
use std::thread::sleep;
use std::time::{Duration, Instant};

use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{msg_send, sel};
use objc2_core_foundation::{CFString, CGPoint};
use objc2_core_graphics::{
    CGError, CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGMouseButton,
    CGWarpMouseCursorPosition,
};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};

use super::cf;
use super::private::{SpaceId, private};
use super::skylight;

/// Shows `space` on `display` through SLSManagedDisplaySetCurrentSpace. The Dock is not told,
/// so Mission Control and the Space-changed notification may disagree afterwards.
pub fn switch_with_skylight(display: &str, space: SpaceId) {
    let p = private();
    let f = p
        .managed_display_set_current_space
        .expect("SLSManagedDisplaySetCurrentSpace is missing");
    let display = CFString::from_str(display);
    unsafe { f(p.connection(), &*display, space) };
}

#[derive(Debug, Clone, Copy)]
pub struct HotKey {
    pub key_code: u16,
    pub modifiers: u64,
    pub enabled: bool,
}

/// "Switch to Desktop N" is symbolic hot key 118 + N - 1 (N = 1...16).
pub fn desktop_hot_key_id(desktop_number: usize) -> i32 {
    118 + desktop_number as i32 - 1
}

pub fn symbolic_hot_key(id: i32) -> Option<HotKey> {
    let p = private();
    let get = p.get_symbolic_hot_key_value?;
    let enabled = p.is_symbolic_hot_key_enabled?;
    let mut key_equivalent = 0u16;
    let mut key_code = 0u16;
    let mut modifiers = 0u64;
    let err = unsafe { get(id, &mut key_equivalent, &mut key_code, &mut modifiers) };
    (err == 0).then(|| HotKey {
        key_code,
        modifiers: modifiers & 0xffff_ffff,
        enabled: unsafe { enabled(id) },
    })
}

/// Modifier keys in press order: (flag, virtual key code of the left-hand key).
const MODIFIER_KEYS: [(u64, u16); 4] = [
    (CGEventFlags::MaskControl.0, 0x3B),
    (CGEventFlags::MaskAlternate.0, 0x3A),
    (CGEventFlags::MaskShift.0, 0x38),
    (CGEventFlags::MaskCommand.0, 0x37),
];

/// Types a shortcut the way a keyboard does: each modifier goes down, then the key, then the
/// modifiers come up. Posting only the key with modifier flags leaves the window server
/// believing the modifiers are still held, which turns later synthesized clicks into
/// Control-clicks.
pub fn post_key(key_code: u16, modifiers: u64) -> Result<(), String> {
    let make = |code: u16, down: bool, flags: u64| {
        let event = CGEvent::new_keyboard_event(None, code, down)
            .ok_or("could not create a keyboard event")?;
        CGEvent::set_flags(Some(&event), CGEventFlags(flags));
        Ok::<_, String>(event)
    };
    let held: Vec<(u64, u16)> = MODIFIER_KEYS
        .into_iter()
        .filter(|(flag, _)| modifiers & flag != 0)
        .collect();
    // Made up front so a failure cannot leave a modifier held down.
    let mut events = Vec::new();
    let mut flags = 0;
    for (flag, code) in &held {
        flags |= flag;
        events.push(make(*code, true, flags)?);
    }
    events.push(make(key_code, true, flags)?);
    events.push(make(key_code, false, flags)?);
    for (flag, code) in held.iter().rev() {
        flags &= !flag;
        events.push(make(*code, false, flags)?);
    }
    for event in &events {
        CGEvent::post(CGEventTapLocation::HIDEventTap, Some(event));
    }
    Ok(())
}

/// Presses the user's "Switch to Desktop N" shortcut. When the shortcut is turned off in
/// System Settings it is enabled only for the key press and turned off again.
pub fn switch_with_hot_key(desktop_number: usize) -> Result<(), String> {
    let id = desktop_hot_key_id(desktop_number);
    let hot_key = symbolic_hot_key(id).ok_or("CGSGetSymbolicHotKeyValue failed")?;
    let set_enabled = private()
        .set_symbolic_hot_key_enabled
        .ok_or("CGSSetSymbolicHotKeyEnabled is missing")?;
    if !hot_key.enabled {
        unsafe { set_enabled(id, true) };
    }
    let posted = post_key(hot_key.key_code, hot_key.modifiers);
    if !hot_key.enabled {
        // The Dock reads the shortcut table when the key arrives, so keep it on briefly.
        sleep(Duration::from_millis(200));
        unsafe { set_enabled(id, false) };
    }
    posted
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveMethod {
    Direct,
    Compat,
}

/// Waits until the window server reports `window` on `space`.
pub fn wait_until_on_space(window: u32, space: SpaceId, timeout: Duration) -> bool {
    let started = Instant::now();
    loop {
        if skylight::spaces_for_window(window).contains(&space) {
            return true;
        }
        if started.elapsed() >= timeout {
            return false;
        }
        sleep(Duration::from_millis(50));
    }
}

/// Phase 1 methods kept for the CLI's measurements; neither moves another app's window on 27.2.
pub fn move_window(window: u32, space: SpaceId, method: MoveMethod) -> Result<(), String> {
    let p = private();
    let cid = p.connection();
    match method {
        MoveMethod::Direct => {
            let f = p
                .move_windows_to_managed_space
                .ok_or("SLSMoveWindowsToManagedSpace is missing")?;
            let windows = cf::number_array(&[i64::from(window)]);
            unsafe { f(cid, windows.as_opaque(), space) };
        }
        MoveMethod::Compat => {
            // yabai's macOS 14.5 workaround: tag the target Space with a workspace number,
            // assign the window to that workspace, then clear the tag.
            const TAG: i32 = 0x7961_6265;
            let set_compat = p
                .space_set_compat_id
                .ok_or("SLSSpaceSetCompatID is missing")?;
            let set_workspace = p
                .set_window_list_workspace
                .ok_or("SLSSetWindowListWorkspace is missing")?;
            unsafe {
                set_compat(cid, space, TAG);
                set_workspace(cid, &window, 1, TAG);
                set_compat(cid, space, 0);
            }
        }
    }
    Ok(())
}

pub const BRIDGED_MOVE_WINDOWS: &CStr = c"SLSBridgedMoveWindowsToManagedSpaceOperation";
pub const BRIDGED_CREATE_SPACE: &CStr = c"SLSBridgedSpaceCreateOperation";
pub const BRIDGED_MOVE_SPACE: &CStr = c"SLSBridgedMoveManagedSpaceToDisplayIndexOperation";
const BRIDGED_FUNCTION: &str = "SLSPerformAsynchronousBridgedWindowManagementOperation";

type PerformBridged = unsafe extern "C" fn(*const AnyObject) -> isize;

/// The file-static entry point that performs an asynchronous bridged operation, found in
/// SkyLight's symbol table (dlsym cannot see it). Looked up once: the walk reads the whole table.
fn perform_bridged() -> Option<PerformBridged> {
    static FUNCTION: OnceLock<Option<usize>> = OnceLock::new();
    let address = (*FUNCTION.get_or_init(|| {
        bridged_function_symbols()
            .into_iter()
            .next()
            .map(|(_, address)| address)
    }))?;
    // SAFETY: the symbol is `f(SLSAsynchronousBridgedWindowManagementOperation *)` per its
    // mangled C++ name.
    Some(unsafe { std::mem::transmute::<usize, PerformBridged>(address) })
}

pub fn bridged_function_symbols() -> Vec<(String, usize)> {
    super::macho::find_symbols("/SkyLight", BRIDGED_FUNCTION)
}

/// Whether every class, method and function the bridged moves and desktop creation use exists.
pub fn bridged_available() -> bool {
    let has = |class: &CStr, selector| {
        AnyClass::get(class).is_some_and(|c| c.instance_method(selector).is_some())
    };
    perform_bridged().is_some()
        && has(BRIDGED_MOVE_WINDOWS, sel!(initWithWindows:spaceID:))
        && has(BRIDGED_CREATE_SPACE, sel!(initWithOptions:values:))
        && has(
            BRIDGED_MOVE_SPACE,
            sel!(initWithSpaceID:displayIdentifier:index:),
        )
}

/// Instance method names of the bridged operation classes and their superclasses, for diagnosis
/// when Apple changes them.
pub fn bridged_operation_methods() -> Vec<String> {
    let mut names = Vec::new();
    for class in [
        BRIDGED_MOVE_WINDOWS,
        BRIDGED_CREATE_SPACE,
        BRIDGED_MOVE_SPACE,
    ] {
        let mut class = AnyClass::get(class);
        while let Some(cls) = class.filter(|c| c.name() != c"NSObject") {
            for method in cls.instance_methods().iter() {
                names.push(format!(
                    "{}::{}",
                    cls.name().to_string_lossy(),
                    method.name().name().to_string_lossy()
                ));
            }
            class = cls.superclass();
        }
    }
    names
}

/// Carries `windows` to `space` with the window server's bridged window-management operation:
/// no pointer, no shortcut, and the screen does not switch. Waits up to `timeout` for each to
/// land and returns the ones that did not.
///
/// Measured on macOS 27.2 with SIP enabled: windows of other apps, minimized ones (they stay
/// minimized) and a hidden app's (it stays hidden) land in 50–180 ms with their frames kept.
/// Releasing the operation before the windows land cancels it, so it is released only once they
/// have; one still pending at the timeout is kept for the rest of the process. The entry point
/// returns no status (the value is nonzero on success), so landing is the only check.
pub fn move_windows_bridged(
    windows: &[u32],
    space: SpaceId,
    timeout: Duration,
) -> Result<Vec<u32>, String> {
    let perform =
        perform_bridged().ok_or(format!("{BRIDGED_FUNCTION} not in SkyLight's symbol table"))?;
    let class = AnyClass::get(BRIDGED_MOVE_WINDOWS)
        .ok_or("SLSBridgedMoveWindowsToManagedSpaceOperation is missing")?;
    let numbers: Vec<Retained<NSNumber>> = windows.iter().map(|w| NSNumber::new_u32(*w)).collect();
    let list = NSArray::from_retained_slice(&numbers);
    let op: Allocated<AnyObject> = unsafe { msg_send![class, alloc] };
    let op: Option<Retained<AnyObject>> =
        unsafe { msg_send![op, initWithWindows: &*list, spaceID: space] };
    let op = op.ok_or("initWithWindows:spaceID: returned nil")?;
    unsafe { perform(&*op) };
    let started = Instant::now();
    loop {
        let pending: Vec<u32> = windows
            .iter()
            .copied()
            .filter(|w| skylight::spaces_for_window(*w) != [space])
            .collect();
        if pending.is_empty() {
            return Ok(pending);
        }
        if started.elapsed() >= timeout {
            std::mem::forget(op);
            return Ok(pending);
        }
        sleep(Duration::from_millis(10));
    }
}

/// Adds a desktop through the bridged operation and returns its id; it goes to the end of a
/// display's row without the screen switching or Mission Control opening (measured on one
/// display, macOS 27.2). On several displays the display it lands on is not measured, so it is
/// moved to the end of `display` when it lands elsewhere.
pub fn create_desktop_bridged(display: &str, timeout: Duration) -> Result<SpaceId, String> {
    let class =
        AnyClass::get(BRIDGED_CREATE_SPACE).ok_or("SLSBridgedSpaceCreateOperation is missing")?;
    let values = NSDictionary::<AnyObject, AnyObject>::new();
    let op: Allocated<AnyObject> = unsafe { msg_send![class, alloc] };
    let op: Option<Retained<AnyObject>> =
        unsafe { msg_send![op, initWithOptions: 0u32, values: &*values] };
    let op = op.ok_or("initWithOptions:values: returned nil")?;
    // Synchronous: the result carries the new desktop's id.
    let result: Option<Retained<AnyObject>> =
        unsafe { msg_send![&*op, performWithWMBridgeDelegate] };
    let result = result.ok_or("the bridged desktop creation returned no result")?;
    let space: SpaceId = unsafe { msg_send![&*result, spaceID] };
    if space == 0 {
        return Err("the bridged desktop creation returned no desktop".into());
    }
    let started = Instant::now();
    while skylight::locate(space).is_none() {
        if started.elapsed() >= timeout {
            return Err(format!("desktop {space} was created but never listed"));
        }
        sleep(Duration::from_millis(20));
    }
    if skylight::locate(space).is_some_and(|(d, _)| d.display == display) {
        return Ok(space);
    }
    let index = skylight::displays()
        .iter()
        .find(|d| d.display == display)
        .map(|d| d.spaces.len())
        .ok_or("the target display is not connected")?;
    move_desktop_bridged(space, display, index, timeout).map_err(|e| {
        format!(
            "desktop {space} was created on another display and did not move to the target: {e}"
        )
    })?;
    Ok(space)
}

/// Moves `space` to the 0-based `index` of `display`'s Spaces (fullscreen ones included) and
/// waits until it is there. Its windows go with it and the screen does not switch, even when
/// `space` is the one showing (measured on one display, macOS 27.2). The order persists across
/// a Dock restart.
pub fn move_desktop_bridged(
    space: SpaceId,
    display: &str,
    index: usize,
    timeout: Duration,
) -> Result<(), String> {
    let class = AnyClass::get(BRIDGED_MOVE_SPACE)
        .ok_or("SLSBridgedMoveManagedSpaceToDisplayIndexOperation is missing")?;
    let identifier = NSString::from_str(display);
    let op: Allocated<AnyObject> = unsafe { msg_send![class, alloc] };
    let op: Option<Retained<AnyObject>> = unsafe {
        msg_send![op, initWithSpaceID: space, displayIdentifier: &*identifier, index: index as u32]
    };
    let op = op.ok_or("initWithSpaceID:displayIdentifier:index: returned nil")?;
    // Asynchronous, like the window move: kept until the desktop arrives.
    let _: () = unsafe { msg_send![&*op, performWithWMBridgeDelegate] };
    let arrived = || {
        skylight::displays()
            .iter()
            .find(|d| d.display == display)
            .and_then(|d| d.spaces.get(index))
            .is_some_and(|s| s.id == space)
    };
    let started = Instant::now();
    while !arrived() {
        if started.elapsed() >= timeout {
            std::mem::forget(op);
            return Err(format!("desktop {space} did not reach position {index}"));
        }
        sleep(Duration::from_millis(10));
    }
    Ok(())
}

/// Where the pointer is, in global top-left points; None when no event could be made to ask.
pub fn pointer_location() -> Option<CGPoint> {
    let event = CGEvent::new(None)?;
    Some(CGEvent::location(Some(&event)))
}

/// Moves the pointer to `point` without posting a mouse event, so nothing under it is clicked or
/// dragged.
pub fn put_pointer(point: CGPoint) -> Result<(), String> {
    match CGWarpMouseCursorPosition(point) {
        CGError::Success => Ok(()),
        err => Err(format!("CGWarpMouseCursorPosition failed: {err:?}")),
    }
}

/// Why a title-bar drag did not carry the window.
#[derive(Debug)]
pub enum DragError {
    /// The window never started moving with the pointer, so the desktop was not switched.
    NotGrabbed,
    Failed(String),
}

impl From<String> for DragError {
    fn from(detail: String) -> Self {
        Self::Failed(detail)
    }
}

/// Moves `window_id` by holding its title bar at `title_bar` with a synthesized drag while
/// switching Space with the desktop shortcut, which carries the window along. The shortcut is
/// pressed only once the window server shows the window following the pointer; a window that
/// does not follow is let go where it is. Moves the pointer and, on success, the screen.
pub fn move_with_drag(
    window_id: u32,
    title_bar: CGPoint,
    desktop_number: usize,
) -> Result<(), DragError> {
    // Measured on macOS 27.2 in 3-point steps 16 ms apart: TextEdit follows from the 2nd step,
    // Discord and Antigravity (Electron) from the 5th. Switching before the window follows
    // leaves it behind.
    const STEP: f64 = 3.0;
    const MAX_STEPS: usize = 30;
    // Steps taken after the window first moves, so the drag is under way when the Space slides.
    const EXTRA_STEPS: usize = 3;
    // Every event is made before the button goes down, so nothing can fail between the press
    // and the release and leave the button held.
    let make = |kind: CGEventType, step: usize| {
        let at = CGPoint {
            x: title_bar.x + step as f64 * STEP,
            y: title_bar.y,
        };
        CGEvent::new_mouse_event(None, kind, at, CGMouseButton::Left)
            .ok_or_else(|| "could not create a mouse event".to_owned())
    };
    let post = |event: &CGEvent| CGEvent::post(CGEventTapLocation::HIDEventTap, Some(event));
    let last = MAX_STEPS + EXTRA_STEPS;
    let hover = make(CGEventType::MouseMoved, 0)?;
    let down = make(CGEventType::LeftMouseDown, 0)?;
    let drags = (0..=last)
        .map(|step| make(CGEventType::LeftMouseDragged, step))
        .collect::<Result<Vec<_>, _>>()?;
    let ups = (0..=last)
        .map(|step| make(CGEventType::LeftMouseUp, step))
        .collect::<Result<Vec<_>, _>>()?;
    let start = super::windows::origin(window_id)
        .ok_or_else(|| "the window server reports no frame for the window".to_owned())?;

    post(&hover);
    sleep(Duration::from_millis(50));
    post(&down);
    let mut followed = None;
    for (step, drag) in drags.iter().enumerate().take(MAX_STEPS + 1).skip(1) {
        sleep(Duration::from_millis(16));
        post(drag);
        if super::windows::origin(window_id).is_some_and(|at| at != start) {
            followed = Some(step);
            break;
        }
    }
    let Some(step) = followed else {
        post(&ups[MAX_STEPS]);
        return Err(DragError::NotGrabbed);
    };
    let held = step + EXTRA_STEPS;
    for drag in &drags[step + 1..=held] {
        sleep(Duration::from_millis(16));
        post(drag);
    }
    let result = switch_with_hot_key(desktop_number);
    // Keep holding while the Space slides over so the window travels with the pointer.
    for _ in 0..12 {
        sleep(Duration::from_millis(60));
        post(&drags[held]);
    }
    post(&ups[held]);
    result.map_err(DragError::Failed)
}
