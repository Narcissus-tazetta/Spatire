//! Writes to the Spaces state: switching the visible Space and moving windows between Spaces.
//! Each method is kept separate so Phase 1 can measure which ones still work.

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
use objc2_foundation::{NSArray, NSNumber};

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
    Bridged,
    BridgedFallback,
    BridgedFunction,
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
        MoveMethod::Bridged => move_with_bridged_operation(window, space, BridgedInvoke::Delegate)?,
        MoveMethod::BridgedFallback => {
            move_with_bridged_operation(window, space, BridgedInvoke::Fallback)?
        }
        MoveMethod::BridgedFunction => {
            move_with_bridged_operation(window, space, BridgedInvoke::Function)?
        }
    }
    Ok(())
}

pub const BRIDGED_CLASS: &std::ffi::CStr = c"SLSBridgedMoveWindowsToManagedSpaceOperation";

/// Instance method names of the bridged operation class and its superclasses, for diagnosis
/// when Apple changes the class.
pub fn bridged_operation_methods() -> Vec<String> {
    let mut names = Vec::new();
    let mut class = AnyClass::get(BRIDGED_CLASS);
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
    names
}

/// The window-management path macOS 26.4+ uses internally (reported to work with SIP enabled by
/// spacemove and Hammerspoon PR #3889). Asynchronous: callers verify with `wait_until_on_space`.
#[derive(Debug, Clone, Copy)]
enum BridgedInvoke {
    /// `-[SLSAsynchronousBridgedWindowManagementOperation performWithWMBridgeDelegate]` (spacemove).
    Delegate,
    /// `-invokeFallback`, the path the class itself offers when no bridge delegate is present.
    Fallback,
    /// The file-static `SLSPerformAsynchronousBridgedWindowManagementOperation` (Hammerspoon #3889).
    Function,
}

const BRIDGED_FUNCTION: &str = "SLSPerformAsynchronousBridgedWindowManagementOperation";

pub fn bridged_function_symbols() -> Vec<(String, usize)> {
    super::macho::find_symbols("/SkyLight", BRIDGED_FUNCTION)
}

fn move_with_bridged_operation(
    window: u32,
    space: SpaceId,
    invoke: BridgedInvoke,
) -> Result<(), String> {
    let cls = AnyClass::get(BRIDGED_CLASS)
        .ok_or("SLSBridgedMoveWindowsToManagedSpaceOperation is missing")?;
    if cls
        .instance_method(sel!(initWithWindows:spaceID:))
        .is_none()
    {
        return Err("bridged operation lacks initWithWindows:spaceID:".into());
    }
    let windows = NSArray::from_retained_slice(&[NSNumber::new_u32(window)]);
    let op: Allocated<AnyObject> = unsafe { msg_send![cls, alloc] };
    let op: Option<Retained<AnyObject>> =
        unsafe { msg_send![op, initWithWindows: &*windows, spaceID: space] };
    let op = op.ok_or("initWithWindows:spaceID: returned nil")?;
    match invoke {
        BridgedInvoke::Delegate => {
            let _: () = unsafe { msg_send![&*op, performWithWMBridgeDelegate] };
        }
        BridgedInvoke::Fallback => {
            let _: () = unsafe { msg_send![&*op, invokeFallback] };
        }
        BridgedInvoke::Function => {
            let (_, address) = bridged_function_symbols()
                .into_iter()
                .next()
                .ok_or("SLSPerformAsynchronousBridgedWindowManagementOperation not in SkyLight's symbol table")?;
            // SAFETY: the symbol is `int64_t f(SLSAsynchronousBridgedWindowManagementOperation *)`
            // per its mangled C++ name.
            let f: unsafe extern "C" fn(*const AnyObject) -> i64 =
                unsafe { std::mem::transmute(address) };
            let status = unsafe { f(&*op) };
            if status != 0 {
                return Err(format!("{BRIDGED_FUNCTION} returned {status}"));
            }
        }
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

/// Moves `window` by holding its title bar with a synthesized drag while switching Space with
/// the desktop shortcut, which carries the window along. Moves the pointer and the screen.
pub fn move_with_drag(title_bar: CGPoint, desktop_number: usize) -> Result<(), String> {
    // Every event is made before the button goes down, so nothing can fail between the press
    // and the release and leave the button held.
    let make = |kind: CGEventType, dx: f64| {
        let at = CGPoint {
            x: title_bar.x + dx,
            y: title_bar.y,
        };
        CGEvent::new_mouse_event(None, kind, at, CGMouseButton::Left)
            .ok_or("could not create a mouse event")
    };
    let post = |event: &CGEvent| CGEvent::post(CGEventTapLocation::HIDEventTap, Some(event));
    // Measured on macOS 27.2: a window drag starts only after about 20 points of travel in
    // frame-paced steps; 8 points in 1-point steps leaves the window in place.
    const STEPS: u32 = 10;
    const STEP: f64 = 3.0;
    let held = f64::from(STEPS) * STEP;
    let hover = make(CGEventType::MouseMoved, 0.0)?;
    let down = make(CGEventType::LeftMouseDown, 0.0)?;
    let drags = (1..=STEPS)
        .map(|step| make(CGEventType::LeftMouseDragged, f64::from(step) * STEP))
        .collect::<Result<Vec<_>, _>>()?;
    let hold = make(CGEventType::LeftMouseDragged, held)?;
    let up = make(CGEventType::LeftMouseUp, held)?;

    post(&hover);
    sleep(Duration::from_millis(50));
    post(&down);
    for drag in &drags {
        sleep(Duration::from_millis(16));
        post(drag);
    }
    let result = switch_with_hot_key(desktop_number);
    // Keep holding while the Space slides over so the window travels with the pointer.
    for _ in 0..12 {
        sleep(Duration::from_millis(60));
        post(&hold);
    }
    post(&up);
    result
}
