//! "Automatically rearrange Spaces based on most recent use" (the Dock's `mru-spaces`). While it
//! is on, bringing forward an app that lives on another desktop moves that desktop next to the
//! current one, so the saved order of desktops drifts and cannot be put back: Mission Control
//! offers no reordering through accessibility, and synthetic drags of its thumbnails are ignored.

use std::thread::sleep;
use std::time::{Duration, Instant};

use objc2_app_kit::NSRunningApplication;
use objc2_core_foundation::{
    CFBoolean, CFPreferencesAppSynchronize, CFPreferencesGetAppBooleanValue,
    CFPreferencesSetAppValue, CFString, CFType,
};
use objc2_foundation::NSString;

const DOCK: &str = "com.apple.dock";
const KEY: &str = "mru-spaces";

pub fn reorders_desktops() -> bool {
    let mut valid: u8 = 0;
    // Read the way the Dock reads it: a missing or malformed value means the default, which is on.
    let value = unsafe {
        CFPreferencesGetAppBooleanValue(
            &CFString::from_str(KEY),
            &CFString::from_str(DOCK),
            &mut valid,
        )
    };
    valid == 0 || value
}

/// Turns the setting off and restarts the Dock, which reads it only at launch.
pub fn turn_off_reordering() -> Result<(), String> {
    write(Some(CFBoolean::new(false)))?;
    restart_dock()
}

/// Removes the value so the system default applies again (used to undo measurements).
pub fn reset_reordering() -> Result<(), String> {
    write(None)?;
    restart_dock()
}

fn write(value: Option<&CFType>) -> Result<(), String> {
    let dock = CFString::from_str(DOCK);
    // SAFETY: the value is a property-list type (a boolean) or None, which removes the key.
    unsafe { CFPreferencesSetAppValue(&CFString::from_str(KEY), value, &dock) };
    if CFPreferencesAppSynchronize(&dock) {
        Ok(())
    } else {
        Err("the Dock's settings could not be written".into())
    }
}

fn running_dock() -> Option<objc2::rc::Retained<NSRunningApplication>> {
    NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(DOCK))
        .iter()
        .find(|app| !app.isTerminated())
}

/// launchd starts the Dock again on its own after it quits.
pub fn restart_dock() -> Result<(), String> {
    let old = running_dock().ok_or("the Dock is not running")?;
    let old_pid = old.processIdentifier();
    if !old.terminate() && !old.forceTerminate() {
        return Err("the Dock did not accept the request to quit".into());
    }
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(10) {
        if let Some(new) = running_dock()
            && new.processIdentifier() != old_pid
            && new.isFinishedLaunching()
        {
            return Ok(());
        }
        sleep(Duration::from_millis(100));
    }
    Err("the Dock did not start again within 10 seconds".into())
}
