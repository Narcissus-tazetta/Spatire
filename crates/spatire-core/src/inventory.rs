//! The windows that exist right now, joined across the window server (Spaces, order, frames),
//! accessibility (titles, minimized state, the element to act on) and the owning app.

use std::collections::{BTreeMap, HashMap};

use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication};
use objc2_application_services::AXUIElement;
use objc2_core_foundation::CFRetained;

use crate::error::SpatireError;
use crate::model::Rect;
use crate::sys::{ax, skylight, windows};

/// Windows smaller than this in either dimension are helpers (tooltips, 1×1 hosts), not windows
/// a person arranges.
pub(crate) const MIN_SIDE: f64 = 60.0;

#[derive(Debug, Clone)]
pub struct LiveWindow {
    pub window_id: u32,
    pub pid: i32,
    pub bundle_id: String,
    pub app_name: String,
    pub title: Option<String>,
    pub frame: Rect,
    pub minimized: bool,
    pub spaces: Vec<u64>,
    /// Absent when the app does not expose the window through accessibility.
    pub element: Option<CFRetained<AXUIElement>>,
}

struct AppInfo {
    bundle_id: String,
    name: String,
    hidden: bool,
}

fn regular_app(pid: i32) -> Option<AppInfo> {
    let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
    if app.activationPolicy() != NSApplicationActivationPolicy::Regular {
        return None;
    }
    Some(AppInfo {
        bundle_id: app.bundleIdentifier()?.to_string(),
        name: app
            .localizedName()
            .map(|n| n.to_string())
            .unwrap_or_default(),
        hidden: app.isHidden(),
    })
}

/// Attribute bit set while a window is ordered in, on whatever Space (measured on macOS 27.2: set
/// for windows of desktops not on screen, clear for minimized windows, windows of hidden apps and
/// windows an app keeps ordered out).
const ORDERED_IN: u64 = 0x2;
/// Tag of a minimized window (as yabai reads it; measured with Calculator).
const MINIMIZED_TAG: u64 = 0x1000_0000_0000_0000;

/// Whether a window accessibility does not know is one a person sees: apps keep windows ordered
/// out that the window server still lists on a Space, such as Chrome's extension bubbles.
fn shown(flags: Option<&skylight::WindowFlags>, app: &AppInfo) -> bool {
    flags
        .is_none_or(|f| f.attributes & ORDERED_IN != 0 || f.tags & MINIMIZED_TAG != 0 || app.hidden)
}

fn rect_from_bounds(bounds: &serde_json::Value) -> Option<Rect> {
    Some(Rect {
        x: bounds["X"].as_f64()?,
        y: bounds["Y"].as_f64()?,
        width: bounds["Width"].as_f64()?,
        height: bounds["Height"].as_f64()?,
    })
}

/// AX windows of an app keyed by window id: the current Space's from kAXWindowsAttribute, the
/// rest found by remote-token scan, which reaches further while a window in `wanted` is missing.
/// The flag is false when the app was too slow to scan fully.
fn ax_windows(pid: i32, wanted: &[u32]) -> (HashMap<u32, ax::AxWindow>, bool) {
    let mut found = HashMap::new();
    for w in ax::windows(pid) {
        if let Some(id) = w.window_id {
            found.entry(id).or_insert(w);
        }
    }
    let missing: Vec<u32> = wanted
        .iter()
        .copied()
        .filter(|id| !found.contains_key(id))
        .collect();
    // Windows not wanted are dropped when accessibility does not list them, so a scan for them
    // would change nothing.
    if missing.is_empty() {
        return (found, true);
    }
    let scan = ax::windows_by_remote_token(pid, ax::BASE_ELEMENT_ID, ax::MAX_ELEMENT_ID, &missing);
    for w in scan.windows {
        if let Some(id) = w.window_id {
            found.entry(id).or_insert(w);
        }
    }
    (found, scan.complete)
}

pub struct Inventory {
    pub windows: Vec<LiveWindow>,
    /// Apps that answered accessibility too slowly: some of their windows may lack a title or
    /// an element to act on.
    pub slow_apps: Vec<String>,
}

struct Candidate {
    info: serde_json::Value,
    window_id: u32,
    pid: i32,
    frame: Rect,
    spaces: Vec<u64>,
}

/// Ordinary app windows on every Space, front to back.
pub fn live_windows() -> Result<Inventory, SpatireError> {
    let infos: Vec<serde_json::Value> = windows::window_info()
        .ok_or_else(|| SpatireError::LayoutUnreadable {
            detail: "the window server returned no window list".into(),
        })?
        .into_iter()
        .filter(|w| w["kCGWindowLayer"].as_i64() == Some(0))
        .collect();

    let ids: Vec<u32> = infos
        .iter()
        .filter_map(|w| w["kCGWindowNumber"].as_u64().map(|v| v as u32))
        .collect();
    // Without these functions every window is kept, as before they were used.
    let flags = skylight::window_flags(&ids);
    let mut apps: BTreeMap<i32, Option<AppInfo>> = BTreeMap::new();
    let mut candidates = Vec::new();
    for info in infos {
        let (Some(window_id), Some(pid), Some(frame)) = (
            info["kCGWindowNumber"].as_u64().map(|v| v as u32),
            info["kCGWindowOwnerPID"].as_i64().map(|v| v as i32),
            rect_from_bounds(&info["kCGWindowBounds"]),
        ) else {
            continue;
        };
        if frame.width < MIN_SIDE || frame.height < MIN_SIDE {
            continue;
        }
        if apps
            .entry(pid)
            .or_insert_with(|| regular_app(pid))
            .is_none()
        {
            continue;
        }
        let spaces = skylight::spaces_for_window(window_id);
        if spaces.is_empty() {
            // Not on any Space: an off-screen buffer or a window being torn down.
            continue;
        }
        candidates.push(Candidate {
            info,
            window_id,
            pid,
            frame,
            spaces,
        });
    }

    // Measured: for about 0.5 s after it is closed a window stays listed, on its Space, while
    // its alpha fades to 0, but accessibility drops it at once. Taking it for open would pair a
    // saved window with it instead of reopening it.
    let kept_without_ax = |c: &Candidate, app: &AppInfo| {
        !c.info["kCGWindowAlpha"].as_f64().is_some_and(|a| a < 1.0)
            && shown(flags.as_ref().and_then(|f| f.get(&c.window_id)), app)
    };
    let mut wanted: HashMap<i32, Vec<u32>> = HashMap::new();
    for c in &candidates {
        if let Some(Some(app)) = apps.get(&c.pid)
            && kept_without_ax(c, app)
        {
            wanted.entry(c.pid).or_default().push(c.window_id);
        }
    }

    let mut ax_by_pid: HashMap<i32, HashMap<u32, ax::AxWindow>> = HashMap::new();
    let mut slow_apps = Vec::new();
    let mut result = Vec::new();
    for c in candidates {
        let Some(Some(app)) = apps.get(&c.pid) else {
            continue;
        };
        let ax_window = ax_by_pid
            .entry(c.pid)
            .or_insert_with(|| {
                let wanted = wanted.get(&c.pid).map_or(&[][..], Vec::as_slice);
                let (found, complete) = ax_windows(c.pid, wanted);
                if !complete {
                    slow_apps.push(app.name.clone());
                }
                found
            })
            .get(&c.window_id);
        // Windows the app reports through AX must be real windows; sheets, popovers and
        // drawers come back with other roles or subroles.
        if let Some(w) = ax_window
            && !matches!(w.subrole.as_deref(), Some("AXStandardWindow" | "AXDialog"))
        {
            continue;
        }
        if ax_window.is_none() && !kept_without_ax(&c, app) {
            continue;
        }
        result.push(LiveWindow {
            window_id: c.window_id,
            pid: c.pid,
            bundle_id: app.bundle_id.clone(),
            app_name: app.name.clone(),
            title: ax_window.and_then(|w| w.title.clone()).or_else(|| {
                c.info
                    .get("kCGWindowName")
                    .and_then(|n| n.as_str())
                    .map(str::to_owned)
            }),
            frame: ax_window.and_then(|w| w.frame).map_or(c.frame, |f| Rect {
                x: f.origin.x,
                y: f.origin.y,
                width: f.size.width,
                height: f.size.height,
            }),
            minimized: ax_window.and_then(|w| w.minimized).unwrap_or(false),
            spaces: c.spaces,
            element: ax_window.map(|w| w.element.clone()),
        });
    }
    Ok(Inventory {
        windows: result,
        slow_apps,
    })
}
