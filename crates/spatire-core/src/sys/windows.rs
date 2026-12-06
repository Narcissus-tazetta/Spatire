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
