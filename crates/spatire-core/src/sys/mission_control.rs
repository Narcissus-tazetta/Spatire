//! Adding desktops through Mission Control's accessibility tree, the only route found that needs
//! neither SIP changes nor private window-server writes. Element identifiers follow
//! Hammerspoon's hs.spaces: "mc.display" (AXDisplayID) → "mc.spaces" → "mc.spaces.add".
//! Up to macOS 15 the tree hangs under the Dock's "mc" group; on macOS 27 (measured 27.2.1) the
//! WindowManager process draws Mission Control and "mc.display" groups are direct children of
//! its application element, while the Dock's tree no longer has "mc".

use std::thread::sleep;
use std::time::{Duration, Instant};

use objc2_app_kit::NSRunningApplication;
use objc2_application_services::{AXError, AXUIElement};
use objc2_core_foundation::{CFRetained, CFString};
use objc2_foundation::NSString;

use super::ax;
use super::private::private;
use super::{skylight, windows};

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
    // even when it was open before: the caller reads window frames next.
    sleep(Duration::from_millis(300));
    result.and(close())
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
        let held: Vec<String> = windows::all_window_info()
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
    result.and(close())
}
