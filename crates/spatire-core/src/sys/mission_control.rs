//! Adding desktops through Mission Control's accessibility tree, the only route found that needs
//! neither SIP changes nor private window-server writes. Element identifiers follow
//! Hammerspoon's hs.spaces: "mc.display" (AXDisplayID) → "mc.spaces" → "mc.spaces.add".
//! Up to macOS 15 the tree hangs under the Dock's "mc" group; on macOS 27 (measured 27.2.1) the
//! WindowManager process draws Mission Control and "mc.display" groups are direct children of
//! its application element, while the Dock's tree no longer has "mc".
//!
//! Windows are also carried between desktops here, by dragging their thumbnail onto a desktop in
//! the Spaces bar as a person would. Unlike holding a title bar, this does not depend on how the
//! app draws its title bar.

use std::thread::sleep;
use std::time::{Duration, Instant};

use objc2_app_kit::NSRunningApplication;
use objc2_application_services::{AXError, AXUIElement};
use objc2_core_foundation::{CFRetained, CFString, CGPoint};
use objc2_core_graphics::{CGEvent, CGEventTapLocation, CGEventType, CGMouseButton};
use objc2_foundation::NSString;

use super::ax;
use super::private::{SpaceId, private};
use super::{skylight, windows};
use crate::report::Reason;

pub fn pid_of(bundle_id: &str) -> Option<i32> {
    let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(
        bundle_id,
    ));
    apps.iter().next().map(|app| app.processIdentifier())
}

pub fn dock_pid() -> Option<i32> {
    pid_of("com.apple.dock")
}

/// The element whose children are the "mc.display" groups, while Mission Control is open.
pub fn mission_control_root() -> Option<CFRetained<AXUIElement>> {
    let has_display = |e: &AXUIElement| {
        ax::elements_attribute(e, "AXChildren")
            .iter()
            .any(|c| identifier(c).as_deref() == Some("mc.display"))
    };
    if let Some(pid) = pid_of("com.apple.WindowManager") {
        let app = ax::application(pid);
        if has_display(&app) {
            return Some(app);
        }
    }
    let dock = ax::application(dock_pid()?);
    mission_control_group(&dock).filter(|mc| has_display(mc))
}

fn identifier(element: &AXUIElement) -> Option<String> {
    ax::string_attribute(element, "AXIdentifier")
}

/// The Mission Control group in the Dock's AX tree; present only while Mission Control is open.
pub fn mission_control_group(dock: &AXUIElement) -> Option<CFRetained<AXUIElement>> {
    ax::elements_attribute(dock, "AXChildren")
        .into_iter()
        .find(|child| identifier(child).as_deref() == Some("mc"))
}

pub fn toggle() -> Result<(), String> {
    let send = private()
        .core_dock_send_notification
        .ok_or("CoreDockSendNotification is missing")?;
    let name = CFString::from_str("com.apple.expose.awake");
    unsafe { send(&*name, std::ptr::null_mut()) };
    Ok(())
}

pub fn wait_until_open(open: bool, timeout: Duration) -> bool {
    let started = Instant::now();
    while started.elapsed() < timeout {
        if mission_control_root().is_some() == open {
            return true;
        }
        sleep(Duration::from_millis(50));
    }
    false
}

/// Indented dump of the Mission Control subtree (role, identifier, title, display id, actions).
pub fn dump(element: &AXUIElement, depth: usize, max_depth: usize, out: &mut Vec<String>) {
    let display = ax::attribute(element, "AXDisplayID")
        .ok()
        .map(|v| super::cf::to_json(&v).to_string());
    out.push(format!(
        "{}{:?} id={:?} title={:?} desc={:?} display={:?} actions={:?}",
        "  ".repeat(depth),
        ax::string_attribute(element, "AXRole"),
        identifier(element),
        ax::string_attribute(element, "AXTitle"),
        ax::string_attribute(element, "AXDescription"),
        display,
        ax::action_names(element),
    ));
    if depth < max_depth {
        for child in ax::elements_attribute(element, "AXChildren") {
            dump(&child, depth + 1, max_depth, out);
        }
    }
}

/// "mc.display" child for a display, or the only one when the display id is not given.
pub fn display_group(mc: &AXUIElement, display_id: Option<u32>) -> Option<CFRetained<AXUIElement>> {
    let displays: Vec<_> = ax::elements_attribute(mc, "AXChildren")
        .into_iter()
        .filter(|c| identifier(c).as_deref() == Some("mc.display"))
        .collect();
    match display_id {
        Some(id) => displays.into_iter().find(|d| {
            ax::attribute(d, "AXDisplayID")
                .ok()
                .and_then(|v| super::cf::to_json(&v).as_u64())
                == Some(u64::from(id))
        }),
        None => displays.into_iter().next(),
    }
}

pub fn find_by_identifier(
    element: &AXUIElement,
    wanted: &str,
    depth: usize,
) -> Option<CFRetained<AXUIElement>> {
    for child in ax::elements_attribute(element, "AXChildren") {
        if identifier(&child).as_deref() == Some(wanted) {
            return Some(child);
        }
        if depth > 0
            && let Some(found) = find_by_identifier(&child, wanted, depth - 1)
        {
            return Some(found);
        }
    }
    None
}

fn space_count() -> usize {
    skylight::displays().iter().map(|d| d.spaces.len()).sum()
}

/// Closes Mission Control and waits until window frames are real again: while it is open or
/// animating, the window server reports every window's frame scaled to its thumbnail.
fn close() -> Result<(), String> {
    toggle()?;
    if !wait_until_open(false, Duration::from_secs(3)) {
        return Err("Mission Control did not close".into());
    }
    if !windows::wait_until_settled(Duration::from_secs(3)) {
        return Err("window frames kept changing after Mission Control closed".into());
    }
    Ok(())
}

/// Closes Mission Control if it is open, so that window frames read next are real.
pub fn ensure_closed() -> Result<(), String> {
    if mission_control_root().is_some() {
        close()
    } else {
        Ok(())
    }
}

/// Presses Mission Control's "add desktop" button `count` times for a display, then closes
/// Mission Control.
pub fn add_desktops(display_id: Option<u32>, count: usize) -> Result<(), String> {
    let was_open = mission_control_root().is_some();
    if !was_open {
        toggle()?;
        if !wait_until_open(true, Duration::from_secs(3)) {
            return Err("Mission Control did not appear in the accessibility tree".into());
        }
    }
    let result = (|| {
        for _ in 0..count {
            let mc = mission_control_root().ok_or("Mission Control closed unexpectedly")?;
            let display = display_group(&mc, display_id).ok_or("no mc.display for the display")?;
            let add = find_by_identifier(&display, "mc.spaces.add", 3)
                .ok_or("no mc.spaces.add button")?;
            let before = space_count();
            match ax::perform(&add, "AXPress") {
                AXError::Success => {}
                err => return Err(format!("AXPress on mc.spaces.add failed: {err:?}")),
            }
            let started = Instant::now();
            while space_count() <= before {
                if started.elapsed() > Duration::from_secs(3) {
                    return Err("Mission Control did not add the desktop".into());
                }
                sleep(Duration::from_millis(50));
            }
        }
        Ok(())
    })();
    // Let Mission Control finish adding the desktop before the close animation starts. Closed
    // even when it was open before: the caller reads window frames next. Not toggled blindly:
    // the person may have closed it already, and toggling would open it again.
    sleep(Duration::from_millis(300));
    result.and(ensure_closed())
}

/// Removes desktop `space` if it is a desktop holding no app window and not on screen. Everything
/// is checked again once Mission Control is open, right before the press, so a desktop that
/// changed in the meantime is never removed. Not used by restore, which never removes a desktop;
/// this exists to clean up after tests.
pub fn remove_desktop(display_id: Option<u32>, space: u64) -> Result<(), String> {
    let was_open = mission_control_root().is_some();
    if !was_open {
        toggle()?;
        if !wait_until_open(true, Duration::from_secs(3)) {
            return Err("Mission Control did not appear in the accessibility tree".into());
        }
    }
    let result = (|| {
        let (display, position) = skylight::locate(space).ok_or("no such Space")?;
        if display.spaces[position - 1].kind != 0 {
            return Err(format!("Space {space} is not a desktop"));
        }
        if skylight::visible_spaces().contains(&space) {
            return Err(format!("Space {space} is on screen; switch away first"));
        }
        let drawer = pid_of("com.apple.WindowManager").map(i64::from);
        // No list must not read as "no windows here".
        let held: Vec<String> = windows::window_info()
            .ok_or("the window server returned no window list")?
            .iter()
            // Each desktop owns a Window Server menu bar window, and while Mission Control is
            // open WindowManager puts a layer-0 window of its own on each; only app windows count.
            .filter(|w| w["kCGWindowLayer"].as_i64() == Some(0))
            .filter(|w| w["kCGWindowOwnerPID"].as_i64() != drawer)
            .filter(|w| {
                w["kCGWindowNumber"]
                    .as_u64()
                    .is_some_and(|id| skylight::spaces_for_window(id as u32) == [space])
            })
            .map(|w| format!("{} {}", w["kCGWindowNumber"], w["kCGWindowOwnerName"]))
            .collect();
        if !held.is_empty() {
            return Err(format!("Space {space} still holds windows: {held:?}"));
        }
        let desktop_number = skylight::desktop_number(space).ok_or("no desktop number")?;
        let mc = mission_control_root().ok_or("Mission Control closed unexpectedly")?;
        let display = display_group(&mc, display_id).ok_or("no mc.display for the display")?;
        let list = find_by_identifier(&display, "mc.spaces.list", 3)
            .ok_or("no mc.spaces.list in Mission Control")?;
        let buttons = ax::elements_attribute(&list, "AXChildren");
        let button = buttons
            .get(position - 1)
            .ok_or("no button at that position")?;
        let title = ax::string_attribute(button, "AXTitle").unwrap_or_default();
        let number: String = title.chars().filter(char::is_ascii_digit).collect();
        if number != desktop_number.to_string() {
            return Err(format!(
                "button {position} is {title:?}, expected desktop {desktop_number}"
            ));
        }
        let before = space_count();
        match ax::perform(button, "AXRemoveDesktop") {
            AXError::Success => {}
            err => return Err(format!("AXRemoveDesktop failed: {err:?}")),
        }
        let started = Instant::now();
        while space_count() >= before {
            if started.elapsed() > Duration::from_secs(3) {
                return Err("Mission Control did not remove the desktop".into());
            }
            sleep(Duration::from_millis(50));
        }
        Ok(())
    })();
    sleep(Duration::from_millis(300));
    result.and(ensure_closed())
}

/// Opens Mission Control and waits until its accessibility tree and the thumbnails' frames are
/// in place.
pub fn open() -> Result<(), String> {
    if mission_control_root().is_none() {
        toggle()?;
        if !wait_until_open(true, Duration::from_secs(3)) {
            return Err("Mission Control did not appear in the accessibility tree".into());
        }
    }
    if !windows::wait_until_settled(Duration::from_secs(3)) {
        return Err("thumbnails kept moving after Mission Control opened".into());
    }
    Ok(())
}

/// Where the window server draws `window_id`. While Mission Control is open that is the
/// window's thumbnail (measured on macOS 27.2: within 2 points of the thumbnail's AX frame).
fn window_bounds(window_id: u32) -> Option<(f64, f64, f64, f64)> {
    windows::all_window_info()
        .into_iter()
        .find(|w| w["kCGWindowNumber"].as_u64() == Some(u64::from(window_id)))
        .and_then(|w| {
            let b = &w["kCGWindowBounds"];
            Some((
                b["X"].as_f64()?,
                b["Y"].as_f64()?,
                b["Width"].as_f64()?,
                b["Height"].as_f64()?,
            ))
        })
}

/// Whether Mission Control has a window thumbnail of desktop `space` at `bounds`. Its thumbnails
/// are buttons identified as `<bundle id>.space.<space id>`.
fn thumbnail_at(display_id: Option<u32>, space: SpaceId, bounds: (f64, f64, f64, f64)) -> bool {
    let Some(mc) = mission_control_root() else {
        return false;
    };
    let Some(group) = display_group(&mc, display_id) else {
        return false;
    };
    let suffix = format!(".space.{space}");
    ax::elements_attribute(&group, "AXChildren")
        .iter()
        .filter(|c| identifier(c).is_some_and(|id| id.ends_with(&suffix)))
        .filter_map(|c| ax::frame(c))
        .any(|f| {
            (f.origin.x - bounds.0).abs() <= 3.0
                && (f.origin.y - bounds.1).abs() <= 3.0
                && (f.size.width - bounds.2).abs() <= 3.0
                && (f.size.height - bounds.3).abs() <= 3.0
        })
}

/// The Spaces bar button of desktop `target`, as long as Mission Control stays open.
fn desktop_button(
    display_id: Option<u32>,
    target: SpaceId,
) -> Result<CFRetained<AXUIElement>, String> {
    let (display, position) = skylight::locate(target).ok_or("the target desktop is gone")?;
    if display.spaces[position - 1].kind != 0 {
        return Err("the target is not a desktop".into());
    }
    // Mission Control numbers desktops per display, unlike the desktop shortcuts (not measured
    // with a second display).
    let number = display.spaces[..position]
        .iter()
        .filter(|s| s.kind == 0)
        .count();
    let mc = mission_control_root().ok_or("Mission Control closed unexpectedly")?;
    let group = display_group(&mc, display_id).ok_or("no mc.display for the display")?;
    let list = find_by_identifier(&group, "mc.spaces.list", 3).ok_or("no mc.spaces.list")?;
    let buttons = ax::elements_attribute(&list, "AXChildren");
    let button = buttons
        .get(position - 1)
        .ok_or("no Spaces bar button at the target's position")?;
    // The title is localized ("Desktop 5", "デスクトップ5"); only its digits are compared.
    let title = ax::string_attribute(button, "AXTitle").unwrap_or_default();
    let digits: String = title.chars().filter(char::is_ascii_digit).collect();
    if digits != number.to_string() {
        return Err(format!(
            "Spaces bar button {position} is {title:?}, expected desktop {number}"
        ));
    }
    Ok(button.clone())
}

/// The point to drop onto a Spaces bar button. Measured on macOS 27.2: the button's AXPosition
/// is the center of its thumbnail, not its corner; dropping at position + size / 2 lands between
/// thumbnails or on the "new full-screen space" slot, which makes the window full screen.
fn drop_point(button: &AXUIElement) -> Option<CGPoint> {
    ax::frame(button).map(|f| f.origin)
}

/// Why a window was not carried.
#[derive(Debug)]
pub enum CarryError {
    /// Nothing was dropped: Mission Control could not be used for this window.
    Unavailable(Reason),
    /// The thumbnail was dropped but the window did not end up on the desktop.
    Failed(Reason),
}

/// Drags `window_id`'s thumbnail in the open Mission Control onto desktop `target` and waits
/// until the window is there. Moves the pointer. A drop that turns the window full screen is
/// undone and reported; that closes Mission Control and changes the desktop on screen.
pub fn carry_window(
    display_id: Option<u32>,
    pid: i32,
    window_id: u32,
    target: SpaceId,
) -> Result<(), CarryError> {
    carry_window_off_by(
        display_id,
        pid,
        window_id,
        target,
        CGPoint { x: 0.0, y: 0.0 },
    )
}

/// `carry_window` dropping `miss` away from the desktop, to try out the recovery from a stray
/// drop.
pub fn carry_window_off_by(
    display_id: Option<u32>,
    pid: i32,
    window_id: u32,
    target: SpaceId,
    miss: CGPoint,
) -> Result<(), CarryError> {
    use CarryError::{Failed, Unavailable};
    // Mission Control only shows the windows of the desktop on screen; for any other window the
    // window server's bounds are its frame, and a drag there would pick up another thumbnail.
    let visible = skylight::visible_spaces();
    let Some(shown_on) = skylight::spaces_for_window(window_id)
        .into_iter()
        .find(|s| visible.contains(s))
    else {
        return Err(Unavailable(Reason::NoThumbnail));
    };
    let (x, y, width, height) = window_bounds(window_id).ok_or(Unavailable(Reason::NoThumbnail))?;
    // Windows Mission Control leaves out (Chrome's extension bubbles) keep their own bounds, and
    // a press there would pick up whatever thumbnail is under it.
    if !thumbnail_at(display_id, shown_on, (x, y, width, height)) {
        return Err(Unavailable(Reason::NoThumbnail));
    }
    let start = CGPoint {
        x: x + width / 2.0,
        y: y + height / 2.0,
    };
    let button = desktop_button(display_id, target).map_err(|e| Unavailable(e.into()))?;
    // The Spaces bar sits collapsed at the top edge and expands, moving its buttons, once a drag
    // reaches it; the drop point is read again after that.
    let collapsed = drop_point(&button)
        .ok_or_else(|| Unavailable("the desktop button has no position".into()))?;
    let bar = CGPoint {
        x: collapsed.x,
        y: 8.0,
    };
    let make = |kind: CGEventType, at: CGPoint| {
        CGEvent::new_mouse_event(None, kind, at, CGMouseButton::Left)
            .ok_or_else(|| Reason::from("could not create a mouse event".to_owned()))
    };
    let post = |event: &CGEvent| CGEvent::post(CGEventTapLocation::HIDEventTap, Some(event));
    let glide =
        |from: CGPoint, to: CGPoint, steps: u32| -> Result<Vec<CFRetained<CGEvent>>, Reason> {
            (1..=steps)
                .map(|i| {
                    let t = f64::from(i) / f64::from(steps);
                    make(
                        CGEventType::LeftMouseDragged,
                        CGPoint {
                            x: from.x + (to.x - from.x) * t,
                            y: from.y + (to.y - from.y) * t,
                        },
                    )
                })
                .collect()
        };
    let hover = make(CGEventType::MouseMoved, start).map_err(CarryError::Unavailable)?;
    let down = make(CGEventType::LeftMouseDown, start).map_err(CarryError::Unavailable)?;
    let to_bar = glide(start, bar, 30).map_err(CarryError::Unavailable)?;
    // Dropped back on its own thumbnail if the second half cannot be made: nothing moves.
    let cancel = make(CGEventType::LeftMouseUp, start).map_err(CarryError::Unavailable)?;

    post(&hover);
    sleep(Duration::from_millis(80));
    post(&down);
    sleep(Duration::from_millis(150));
    for event in &to_bar {
        post(event);
        sleep(Duration::from_millis(16));
    }
    sleep(Duration::from_millis(400));
    let second_half = drop_point(&button)
        .ok_or_else(|| Reason::from("the desktop button lost its position".to_owned()))
        .and_then(|end| {
            let end = CGPoint {
                x: end.x + miss.x,
                y: end.y + miss.y,
            };
            let path = glide(bar, end, 15)?;
            let up = make(CGEventType::LeftMouseUp, end)?;
            Ok((path, up))
        });
    let (path, up) = match second_half {
        Ok(events) => events,
        Err(reason) => {
            post(&cancel);
            return Err(Unavailable(reason));
        }
    };
    for event in &path {
        post(event);
        sleep(Duration::from_millis(16));
    }
    // Held still over the desktop so Mission Control registers it as the drop target.
    sleep(Duration::from_millis(400));
    if let Some(last) = path.last() {
        post(last);
    }
    sleep(Duration::from_millis(150));
    post(&up);

    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(2) {
        let spaces = skylight::spaces_for_window(window_id);
        if spaces == [target] {
            return Ok(());
        }
        let full_screen = spaces
            .iter()
            .any(|s| skylight::locate(*s).is_some_and(|(d, i)| d.spaces[i - 1].kind == 4));
        if full_screen {
            return Err(Failed(leave_full_screen(pid, window_id)));
        }
        sleep(Duration::from_millis(50));
    }
    Err(Failed(Reason::DidNotLand))
}

/// Takes a window that a stray drop made full screen back out of it. Closes Mission Control:
/// measured on macOS 27.2, setting AXFullScreen fails while it is open and works once it is
/// closed. The window then lands on the first desktop, not the one it came from, and that
/// desktop comes on screen.
fn leave_full_screen(pid: i32, window_id: u32) -> Reason {
    if ensure_closed().is_err() {
        return Reason::LeftInFullScreen;
    }
    // A window between Spaces (or gone) is on none, which is not back on a desktop.
    let on_desktop = || {
        let spaces = skylight::spaces_for_window(window_id);
        !spaces.is_empty()
            && spaces
                .iter()
                .all(|s| skylight::locate(*s).is_some_and(|(d, i)| d.spaces[i - 1].kind == 0))
    };
    // The full-screen animation may still be running, and the window refuses until it ends.
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(4) {
        let window =
            ax::windows_by_remote_token(pid, ax::BASE_ELEMENT_ID, ax::MAX_ELEMENT_ID, &[window_id])
                .windows
                .into_iter()
                .find(|w| w.window_id == Some(window_id));
        if let Some(window) = window
            && ax::set_bool(&window.element, "AXFullScreen", false) == AXError::Success
        {
            let left = Instant::now();
            while left.elapsed() < Duration::from_secs(3) {
                if on_desktop() {
                    let _ = windows::wait_until_settled(Duration::from_secs(2));
                    return Reason::TurnedFullScreenUndone;
                }
                sleep(Duration::from_millis(100));
            }
            return Reason::LeftInFullScreen;
        }
        sleep(Duration::from_millis(250));
    }
    Reason::LeftInFullScreen
}
