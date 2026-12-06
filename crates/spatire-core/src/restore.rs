//! Puts a saved layout back: adds missing desktops, launches apps that are not running, reopens
//! closed Finder windows, carries windows to their saved desktop, then sets their frames. Never
//! removes a desktop, quits an app or asks an app for a new window.

use std::collections::BTreeSet;
use std::thread::sleep;
use std::time::{Duration, Instant};

use objc2_application_services::{AXError, AXUIElement};
use objc2_core_foundation::{CFRetained, CGPoint, CGSize};

use crate::error::SpatireError;
use crate::inventory::{self, LiveWindow};
use crate::matching::{self, LiveFolder, LiveSpace};
use crate::model::{Rect, Snapshot, SpaceKind, WindowSnapshot};
use crate::sys::skylight::{self, DisplayEntry};
use crate::sys::{apps, ax, boot, finder, mission_control, space_ops, windows};

const FINDER: &str = "com.apple.finder";

/// Desktop shortcuts exist for desktops 1 to 16 only.
const MAX_SHORTCUT_DESKTOP: usize = 16;
/// How far a placed window may end up from its saved frame and still count as placed; apps
/// round sizes to their content (terminal cells, minimum sizes).
const PLACEMENT_TOLERANCE: f64 = 24.0;
/// Launched apps are waited for until their windows stop changing for this long…
const LAUNCH_QUIET: Duration = Duration::from_secs(1);
/// …or this long has passed in all.
const LAUNCH_WAIT: Duration = Duration::from_secs(15);

#[derive(Debug, Default, Clone)]
pub struct RestoreOutcome {
    pub created_desktops: u32,
    pub moved_windows: u32,
    pub placed_windows: u32,
    pub reopened_windows: u32,
    pub launched_apps: u32,
    /// What could not be restored and why.
    pub problems: Vec<String>,
    /// In a dry run, the steps a restore would take.
    pub planned: Vec<String>,
}

fn live_spaces(display: &DisplayEntry) -> Vec<LiveSpace> {
    display
        .spaces
        .iter()
        .map(|s| LiveSpace {
            id: s.id,
            uuid: s.uuid.clone(),
            kind: SpaceKind::from_type(s.kind),
        })
        .collect()
}

/// For each saved display, the live display standing in for it.
fn pick_displays<'a>(
    snapshot: &Snapshot,
    live: &'a [DisplayEntry],
) -> Vec<Option<&'a DisplayEntry>> {
    let saved: Vec<&str> = snapshot.displays.iter().map(|d| d.uuid.as_str()).collect();
    let live_ids: Vec<&str> = live.iter().map(|d| d.display.as_str()).collect();
    matching::assign_displays(&saved, &live_ids)
        .into_iter()
        .map(|i| i.map(|i| &live[i]))
        .collect()
}

fn label(w: &WindowSnapshot) -> String {
    match w.title.as_deref() {
        Some(t) if !t.is_empty() => format!("{} “{}”", w.app_name, t),
        _ => w.app_name.clone(),
    }
}

/// Saved windows paired with the desktop they belong on, for every display still connected.
fn targets(
    snapshot: &Snapshot,
    live: &[DisplayEntry],
    outcome: &mut RestoreOutcome,
) -> Vec<(WindowSnapshot, u64)> {
    let mut result = Vec::new();
    let picked = pick_displays(snapshot, live);
    for (index, (saved, display)) in snapshot.displays.iter().zip(picked).enumerate() {
        let Some(display) = display else {
            outcome
                .problems
                .push(format!("display {} is not connected", index + 1));
            continue;
        };
        let mapping = matching::map_spaces(&saved.spaces, &live_spaces(display));
        for (space, target) in saved.spaces.iter().zip(mapping.targets) {
            match target {
                Some(target) => result.extend(space.windows.iter().map(|w| (w.clone(), target))),
                // Only a dry run gets here: a real restore has added the missing desktops.
                None if space.kind == SpaceKind::Desktop => outcome.planned.extend(
                    space
                        .windows
                        .iter()
                        .map(|w| format!("move {} to a new desktop", label(w))),
                ),
                None => outcome.problems.extend(
                    space
                        .windows
                        .iter()
                        .map(|w| format!("{} was in full screen; left as is", label(w))),
                ),
            }
        }
    }
    result
}

fn add_missing_desktops(
    snapshot: &Snapshot,
    dry_run: bool,
    outcome: &mut RestoreOutcome,
) -> Result<(), SpatireError> {
    let live = skylight::displays();
    let picked = pick_displays(snapshot, &live);
    for (index, (saved, display)) in snapshot.displays.iter().zip(picked).enumerate() {
        let Some(display) = display else {
            continue;
        };
        let missing = matching::map_spaces(&saved.spaces, &live_spaces(display)).missing_desktops;
        if missing == 0 {
            continue;
        }
        if dry_run {
            outcome
                .planned
                .push(format!("add {missing} desktop(s) to display {}", index + 1));
            continue;
        }
        // Without an id Mission Control's first display would get the desktops.
        let display_id = if live.len() > 1 {
            Some(
                skylight::display_id_for_uuid(&display.display).ok_or_else(|| {
                    SpatireError::System(format!(
                        "display {} has no display id to find it in Mission Control",
                        index + 1
                    ))
                })?,
            )
        } else {
            None
        };
        let before = skylight::displays()
            .iter()
            .map(|d| d.spaces.len())
            .sum::<usize>();
        let added = mission_control::add_desktops(display_id, missing);
        let after = skylight::displays()
            .iter()
            .map(|d| d.spaces.len())
            .sum::<usize>();
        outcome.created_desktops += after.saturating_sub(before) as u32;
        added.map_err(SpatireError::System)?;
    }
    Ok(())
}

fn wait_until_visible(space: u64, timeout: Duration) -> bool {
    let started = Instant::now();
    while started.elapsed() < timeout {
        if skylight::visible_spaces().contains(&space) {
            return true;
        }
        sleep(Duration::from_millis(50));
    }
    false
}

/// Shows `space` and waits for the slide animation to settle.
fn go_to(space: u64) -> Result<(), String> {
    if skylight::visible_spaces().contains(&space) {
        return Ok(());
    }
    let number = skylight::desktop_number(space).ok_or("the desktop no longer exists")?;
    if number > MAX_SHORTCUT_DESKTOP {
        return Err(format!(
            "desktop {number} has no keyboard shortcut (only 1–16 do)"
        ));
    }
    space_ops::switch_with_hot_key(number)?;
    if !wait_until_visible(space, Duration::from_secs(2)) {
        return Err(format!("desktop {number} did not come on screen"));
    }
    sleep(Duration::from_millis(350));
    Ok(())
}

fn element_for(window: &LiveWindow) -> Option<CFRetained<AXUIElement>> {
    window.element.clone().or_else(|| {
        ax::windows(window.pid)
            .into_iter()
            .find(|w| w.window_id == Some(window.window_id))
            .map(|w| w.element)
    })
}

fn move_window(window: &LiveWindow, target: u64) -> Result<(), String> {
    let source = *window.spaces.first().ok_or("the window is on no desktop")?;
    let target_number =
        skylight::desktop_number(target).ok_or("the target desktop no longer exists")?;
    if target_number > MAX_SHORTCUT_DESKTOP {
        return Err(format!(
            "desktop {target_number} has no keyboard shortcut (only 1–16 do)"
        ));
    }
    go_to(source)?;
    let element =
        element_for(window).ok_or("the app does not expose the window to accessibility")?;
    if !window.minimized {
        return carry(window, &element, target, target_number);
    }
    // A minimized window has no title bar on screen to carry.
    set_minimized(&element, false)?;
    let carried = carry(window, &element, target, target_number);
    if carried.is_err() {
        // Leave it as it was found rather than open on the wrong desktop.
        set_minimized(&element, true)?;
    }
    carried
}

fn carry(
    window: &LiveWindow,
    element: &AXUIElement,
    target: u64,
    target_number: usize,
) -> Result<(), String> {
    match ax::raise(window.pid, element) {
        AXError::Success => {}
        err => return Err(format!("could not bring the window to the front ({err:?})")),
    }
    sleep(Duration::from_millis(250));
    let frame = ax::frame(element).ok_or("the window reports no frame")?;
    let handle =
        ax::drag_handle(window.window_id, frame).ok_or("no free spot in the title bar to hold")?;
    space_ops::move_with_drag(handle, target_number)?;
    if space_ops::wait_until_on_space(window.window_id, target, Duration::from_millis(1500)) {
        Ok(())
    } else {
        Err("the window did not follow the drag".into())
    }
}

/// Minimizes or brings back a window and waits until it reports the new state.
fn set_minimized(element: &AXUIElement, minimized: bool) -> Result<(), String> {
    if ax::bool_attribute(element, "AXMinimized") == Some(minimized) {
        return Ok(());
    }
    match ax::set_bool(element, "AXMinimized", minimized) {
        AXError::Success => {}
        err => return Err(format!("could not change minimizing ({err:?})")),
    }
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(2) {
        if ax::bool_attribute(element, "AXMinimized") == Some(minimized) {
            // The genie animation runs on after the attribute flips.
            sleep(Duration::from_millis(400));
            return Ok(());
        }
        sleep(Duration::from_millis(50));
    }
    Err(if minimized {
        "the window did not minimize".into()
    } else {
        "the window did not come back from the Dock".into()
    })
}

fn place(window: &LiveWindow, saved: &WindowSnapshot) -> Result<(), String> {
    let element =
        element_for(window).ok_or("the app does not expose the window to accessibility")?;
    // A minimized window ignores frame changes until it is back.
    set_minimized(&element, false)?;
    let size = CGSize {
        width: saved.frame.width,
        height: saved.frame.height,
    };
    // Size, position, size: a window near a screen edge may refuse the position until it is
    // small enough, and the first size may be clamped by the old position.
    ax::set_size(&element, size);
    ax::set_position(
        &element,
        CGPoint {
            x: saved.frame.x,
            y: saved.frame.y,
        },
    );
    ax::set_size(&element, size);
    let now = ax::frame(&element).ok_or("the window reports no frame")?;
    let now = Rect {
        x: now.origin.x,
        y: now.origin.y,
        width: now.size.width,
        height: now.size.height,
    };
    let placed = if now.distance(&saved.frame) <= PLACEMENT_TOLERANCE {
        Ok(())
    } else {
        Err(format!(
            "ended at {:.0},{:.0} {:.0}×{:.0}",
            now.x, now.y, now.width, now.height
        ))
    };
    set_minimized(&element, saved.minimized)?;
    placed
}

/// The folder each Finder window shows, by window id; None when Finder could not be asked.
fn finder_folders(outcome: &mut RestoreOutcome) -> Option<Vec<(u32, Option<String>)>> {
    match finder::windows() {
        Ok(list) => Some(
            list.into_iter()
                .map(|w| (w.finder_id as u32, w.path))
                .collect(),
        ),
        Err(e) => {
            outcome.problems.push(format!(
                "could not ask Finder which folders its windows show ({e}); Finder windows were matched by title only"
            ));
            None
        }
    }
}

/// Opens a Finder window on `path` on desktop `target` and returns it once accessibility
/// can act on it.
fn reopen_finder_window(path: &str, target: u64) -> Result<LiveWindow, String> {
    go_to(target)?;
    let id = finder::open_window(path)?;
    // Measured: listed by the window server and accessibility within about 0.3 s.
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(3) {
        let pid = windows::all_window_info()
            .into_iter()
            .find(|w| w["kCGWindowNumber"].as_u64() == Some(u64::from(id)))
            .and_then(|w| w["kCGWindowOwnerPID"].as_i64());
        if let Some(pid) = pid
            && let Some(w) = ax::windows(pid as i32)
                .into_iter()
                .find(|w| w.window_id == Some(id))
            && let Some(frame) = w.frame
        {
            return Ok(LiveWindow {
                window_id: id,
                pid: pid as i32,
                bundle_id: FINDER.into(),
                app_name: String::new(),
                title: w.title,
                frame: Rect {
                    x: frame.origin.x,
                    y: frame.origin.y,
                    width: frame.size.width,
                    height: frame.size.height,
                },
                minimized: false,
                // Measured to be the desktop on screen; if not, the move step carries it.
                spaces: skylight::spaces_for_window(id),
                element: Some(w.element),
            });
        }
        sleep(Duration::from_millis(50));
    }
    Err("the new window did not show up".into())
}

/// Ordinary-sized windows of the given processes, for telling when a launch has settled.
fn windows_of(pids: &[i32]) -> Vec<u64> {
    windows::all_window_info()
        .into_iter()
        .filter(|w| {
            w["kCGWindowLayer"].as_i64() == Some(0)
                && w["kCGWindowOwnerPID"]
                    .as_i64()
                    .is_some_and(|pid| pids.contains(&(pid as i32)))
                && w["kCGWindowBounds"]["Width"].as_f64() >= Some(inventory::MIN_SIDE)
                && w["kCGWindowBounds"]["Height"].as_f64() >= Some(inventory::MIN_SIDE)
        })
        .filter_map(|w| w["kCGWindowNumber"].as_u64())
        .collect()
}

/// Launches the apps of saved windows that are not running and waits until they have finished
/// launching and their windows stop changing. Returns the apps that could not be launched,
/// whose windows need no further report.
fn launch_closed_apps(
    wanted: &[(WindowSnapshot, u64)],
    dry_run: bool,
    outcome: &mut RestoreOutcome,
) -> BTreeSet<String> {
    let mut closed: Vec<(String, String)> = Vec::new();
    for (w, _) in wanted {
        if !closed.iter().any(|(b, _)| *b == w.bundle_id) && !apps::is_running(&w.bundle_id) {
            closed.push((w.bundle_id.clone(), w.app_name.clone()));
        }
    }
    let mut skipped = BTreeSet::new();
    if dry_run {
        for (bundle_id, name) in closed {
            if apps::is_installed(&bundle_id) {
                outcome.planned.push(format!("launch {name}"));
            } else {
                outcome
                    .problems
                    .push(format!("{name} was not launched: it is not installed"));
            }
            skipped.insert(bundle_id);
        }
        return skipped;
    }
    let bundle_ids: Vec<String> = closed.iter().map(|(b, _)| b.clone()).collect();
    let mut pids = Vec::new();
    for ((bundle_id, name), result) in closed.into_iter().zip(apps::launch_all(&bundle_ids)) {
        match result {
            Ok(pid) => {
                outcome.launched_apps += 1;
                pids.push(pid);
            }
            Err(e) => {
                outcome
                    .problems
                    .push(format!("{name} was not launched: {e}"));
                skipped.insert(bundle_id);
            }
        }
    }
    if pids.is_empty() {
        return skipped;
    }
    // Measured: Calculator and TextEdit (restoring two documents) list their windows within
    // 0.5 s, all on the desktop on screen; apps that are slower or swap a splash window for the
    // main one are why the wait looks for quiet rather than a count.
    let started = Instant::now();
    let mut last = windows_of(&pids);
    let mut quiet_since = Instant::now();
    while started.elapsed() < LAUNCH_WAIT {
        sleep(Duration::from_millis(100));
        let now = windows_of(&pids);
        if now != last {
            last = now;
            quiet_since = Instant::now();
            continue;
        }
        if quiet_since.elapsed() >= LAUNCH_QUIET
            && pids.iter().all(|p| apps::finished_launching(*p))
        {
            return skipped;
        }
    }
    outcome.problems.push(format!(
        "launched apps were still opening windows after {} s; later windows were not restored",
        LAUNCH_WAIT.as_secs()
    ));
    skipped
}

pub fn restore(
    snapshot: &Snapshot,
    dry_run: bool,
    reopen_finder_windows: bool,
    launch_apps: bool,
) -> Result<RestoreOutcome, SpatireError> {
    if !ax::is_trusted() {
        return Err(SpatireError::AccessibilityDenied);
    }
    // Frames read while Mission Control is open are its thumbnails, not the windows.
    mission_control::ensure_closed().map_err(SpatireError::System)?;
    let mut outcome = RestoreOutcome::default();
    let visible_before = skylight::visible_spaces();
    let same_boot = snapshot.boot_time.is_some() && snapshot.boot_time == boot::boot_time();
    add_missing_desktops(snapshot, dry_run, &mut outcome)?;

    let live_displays = skylight::displays();
    let wanted = targets(snapshot, &live_displays, &mut outcome);
    // Launched before the inventory so their windows are in it; they open on the desktop on
    // screen and the move step carries them from there.
    let not_launched = if launch_apps {
        launch_closed_apps(&wanted, dry_run, &mut outcome)
    } else {
        BTreeSet::new()
    };
    let inventory = inventory::live_windows();
    outcome.problems.extend(
        inventory
            .slow_apps
            .iter()
            .map(|app| format!("{app} answered too slowly; some of its windows may not be found")),
    );
    let live = inventory.windows;
    let folders = if wanted.iter().any(|(w, _)| w.finder_path.is_some()) {
        finder_folders(&mut outcome)
    } else {
        None
    };
    let folder_of = |w: &LiveWindow| match &folders {
        Some(list) if w.bundle_id == FINDER => list
            .iter()
            .find(|(id, _)| *id == w.window_id)
            .map_or(LiveFolder::Unknown, |(_, path)| {
                LiveFolder::Known(path.clone())
            }),
        _ => LiveFolder::Unknown,
    };

    // Pair saved and live windows app by app.
    let mut pairs: Vec<(WindowSnapshot, u64, &LiveWindow)> = Vec::new();
    let mut unmatched: Vec<(WindowSnapshot, u64)> = Vec::new();
    let mut bundles: Vec<&str> = wanted.iter().map(|(w, _)| w.bundle_id.as_str()).collect();
    bundles.sort_unstable();
    bundles.dedup();
    for bundle in bundles {
        let saved: Vec<&(WindowSnapshot, u64)> = wanted
            .iter()
            .filter(|(w, _)| w.bundle_id == bundle)
            .collect();
        let candidates: Vec<&LiveWindow> = live.iter().filter(|w| w.bundle_id == bundle).collect();
        let matched = matching::match_windows(
            &saved.iter().map(|(w, _)| w).collect::<Vec<_>>(),
            &candidates
                .iter()
                .map(|w| matching::LiveWindow {
                    window_id: w.window_id,
                    bundle_id: w.bundle_id.clone(),
                    title: w.title.clone(),
                    frame: w.frame,
                    folder: folder_of(w),
                })
                .collect::<Vec<_>>(),
            same_boot,
        );
        for ((saved_window, target), live_index) in saved.into_iter().zip(matched) {
            match live_index {
                Some(i) => pairs.push((saved_window.clone(), *target, candidates[i])),
                None => unmatched.push((saved_window.clone(), *target)),
            }
        }
    }

    let mut reopened: Vec<(WindowSnapshot, u64, LiveWindow)> = Vec::new();
    for (saved, target) in unmatched {
        let path = match &saved.finder_path {
            Some(path) if reopen_finder_windows && saved.bundle_id == FINDER => path,
            // Already reported (not installed) or planned (dry-run launch).
            _ if not_launched.contains(&saved.bundle_id) => continue,
            _ => {
                outcome
                    .problems
                    .push(format!("{} is not open", label(&saved)));
                continue;
            }
        };
        if !std::path::Path::new(path).is_dir() {
            outcome.problems.push(format!(
                "{} was not reopened: {path} no longer exists",
                label(&saved)
            ));
            continue;
        }
        if dry_run {
            outcome.planned.push(format!(
                "open a Finder window on {path} on desktop {}",
                skylight::desktop_number(target).map_or("?".into(), |n| n.to_string())
            ));
            continue;
        }
        match reopen_finder_window(path, target) {
            Ok(window) => {
                outcome.reopened_windows += 1;
                reopened.push((saved, target, window));
            }
            Err(e) => outcome
                .problems
                .push(format!("could not reopen {}: {e}", label(&saved))),
        }
    }
    pairs.extend(reopened.iter().map(|(s, t, w)| (s.clone(), *t, w)));

    let mut moved = vec![false; pairs.len()];
    let mut stuck = vec![false; pairs.len()];
    for (i, (saved, target, window)) in pairs.iter().enumerate() {
        if window.spaces == [*target] {
            continue;
        }
        if dry_run {
            outcome.planned.push(format!(
                "move {} to desktop {}",
                label(saved),
                skylight::desktop_number(*target).map_or("?".into(), |n| n.to_string())
            ));
            continue;
        }
        match move_window(window, *target) {
            Ok(()) => {
                outcome.moved_windows += 1;
                moved[i] = true;
            }
            Err(e) => {
                stuck[i] = true;
                outcome
                    .problems
                    .push(format!("could not move {}: {e}", label(saved)));
            }
        }
    }

    for (i, (saved, _, window)) in pairs.iter().enumerate() {
        // The saved frame belongs to the other desktop's arrangement; applying it here would
        // pile the window onto whatever this desktop holds.
        if stuck[i] {
            continue;
        }
        // A carried window lands wherever the drag let go, so its old frame no longer holds.
        let in_place = !moved[i]
            && window.minimized == saved.minimized
            && window.frame.distance(&saved.frame) <= 1.0;
        if in_place {
            continue;
        }
        if dry_run {
            outcome.planned.push(format!("place {}", label(saved)));
            continue;
        }
        match place(window, saved) {
            Ok(()) => outcome.placed_windows += 1,
            Err(e) => outcome
                .problems
                .push(format!("could not place {}: {e}", label(saved))),
        }
    }

    if !dry_run {
        // Return each display to what it was showing.
        for space in visible_before {
            if skylight::visible_spaces().contains(&space) {
                continue;
            }
            let result = if skylight::desktop_number(space).is_some() {
                go_to(space)
            } else {
                Err("it was a full-screen app, which has no shortcut to switch to".into())
            };
            if let Err(e) = result {
                outcome
                    .problems
                    .push(format!("could not go back to the starting screen: {e}"));
            }
        }
    }
    Ok(outcome)
}
