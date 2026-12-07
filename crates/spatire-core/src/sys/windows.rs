use std::thread::sleep;
use std::time::{Duration, Instant};

use objc2_core_foundation::CFType;
use objc2_core_graphics::{CGWindowListCopyWindowInfo, CGWindowListOption, kCGNullWindowID};
use serde_json::Value;

use super::cf;

/// Every window the window server knows about, on all Spaces (kCGWindowListOptionAll); None when
/// the window server gave no list (CGWindowListCopyWindowInfo returns NULL on error).
pub fn window_info() -> Option<Vec<Value>> {
    let option = CGWindowListOption::OptionAll | CGWindowListOption::ExcludeDesktopElements;
    let array = CGWindowListCopyWindowInfo(option, kCGNullWindowID)?;
    let array: &objc2_core_foundation::CFArray<CFType> = unsafe { array.cast_unchecked() };
    Some(array.iter().map(|d| cf::to_json(&d)).collect())
}

/// Where the window server draws one window: its kCGWindowBounds origin (top-left points).
pub fn origin(window_id: u32) -> Option<(f64, f64)> {
    let array = CGWindowListCopyWindowInfo(CGWindowListOption::OptionIncludingWindow, window_id)?;
    let array: &objc2_core_foundation::CFArray<CFType> = unsafe { array.cast_unchecked() };
    let first = array.iter().next()?;
    let info = cf::to_json(&first);
    Some((
        info["kCGWindowBounds"]["X"].as_f64()?,
        info["kCGWindowBounds"]["Y"].as_f64()?,
    ))
}

/// `window_info`, with no windows when the window server gave no list.
pub fn all_window_info() -> Vec<Value> {
    window_info().unwrap_or_default()
}

/// Waits until no ordinary window's frame changes between two reads 100 ms apart, so frames read
/// afterwards are not mid-animation. Returns false on timeout.
pub fn wait_until_settled(timeout: Duration) -> bool {
    let frames = || -> Vec<Value> {
        all_window_info()
            .into_iter()
            .filter(|w| w["kCGWindowLayer"].as_i64() == Some(0))
            .map(|w| w["kCGWindowBounds"].clone())
            .collect()
    };
    let started = Instant::now();
    let mut last = frames();
    while started.elapsed() < timeout {
        sleep(Duration::from_millis(100));
        let now = frames();
        if now == last {
            return true;
        }
        last = now;
    }
    false
}

/// Waits until the app windows (their ids and frames) have not changed for `quiet`, polling every
/// half second. Meant for login, while macOS is still reopening apps and their windows. Returns
/// false on timeout.
pub fn wait_until_quiet(quiet: Duration, timeout: Duration) -> bool {
    let read = || -> Option<Vec<(u64, String)>> {
        let mut windows: Vec<(u64, String)> = window_info()?
            .into_iter()
            .filter(|w| w["kCGWindowLayer"].as_i64() == Some(0))
            .map(|w| {
                let id = w["kCGWindowNumber"].as_u64().unwrap_or(0);
                (id, w["kCGWindowBounds"].to_string())
            })
            .collect();
        windows.sort();
        Some(windows)
    };
    let started = Instant::now();
    let mut last = read();
    let mut unchanged_since = Instant::now();
    while started.elapsed() < timeout {
        sleep(Duration::from_millis(500));
        let now = read();
        // No list at all says nothing about whether apps are still opening windows.
        if now.is_none() || now != last {
            unchanged_since = Instant::now();
            last = now;
        } else if unchanged_since.elapsed() >= quiet {
            return true;
        }
    }
    false
}
