//! Puts a saved layout back: adds missing desktops, puts desktops in their saved order, launches
//! apps that are not running, reopens closed Finder windows, carries windows to their saved
//! desktop, then sets their frames. Never removes a desktop, quits an app or asks an app for a new
//! window.

use std::collections::BTreeSet;
use std::thread::sleep;
use std::time::{Duration, Instant};

use objc2_application_services::{AXError, AXUIElement};
use objc2_core_foundation::{CFRetained, CGPoint, CGSize};

use crate::error::SpatireError;
use crate::inventory::{self, LiveWindow};
use crate::matching::{self, LiveFolder, LiveSpace};
use crate::model::{Rect, Snapshot, SpaceKind, WindowSnapshot};
use crate::report::{LaunchFailure, Problem, Reason, WindowLabel};
use crate::sys::skylight::{self, DisplayEntry};
use crate::sys::{apps, ax, boot, finder, mission_control, space_ops, windows};

const FINDER: &str = "com.apple.finder";
const BRIDGED_MISSING: &str =
    "the system functions for moving windows and desktops without switching are missing";

/// Desktop shortcuts exist for desktops 1 to 16 only.
const MAX_SHORTCUT_DESKTOP: usize = 16;
/// How far a placed window may end up from its saved frame and still count as placed; apps
/// round sizes to their content (terminal cells, minimum sizes).
const PLACEMENT_TOLERANCE: f64 = 24.0;
/// Launched apps are waited for until their windows stop changing for this long…
const LAUNCH_QUIET: Duration = Duration::from_secs(1);
/// …or this long has passed in all.
const LAUNCH_WAIT: Duration = Duration::from_secs(15);
/// How long an app may take to hide or show, and to draw its windows once shown.
const HIDDEN_APP_WAIT: Duration = Duration::from_secs(1);
/// How long a bridged move or desktop creation may take; measured at 50–180 ms on macOS 27.2.
const BRIDGED_WAIT: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Moved {
    No,
    Bridged,
    /// By a title-bar drag or Mission Control.
    Carried,
}

#[derive(Debug, Default, Clone)]
pub struct RestoreOutcome {
    pub created_desktops: u32,
    pub reordered_desktops: u32,
    pub moved_windows: u32,
    pub placed_windows: u32,
    pub reopened_windows: u32,
    pub launched_apps: u32,
    /// What could not be restored and why.
    pub problems: Vec<Problem>,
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

fn label(w: &WindowSnapshot) -> WindowLabel {
    WindowLabel::of(w)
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
            outcome.problems.push(Problem::DisplayNotConnected {
                display: index as u32 + 1,
            });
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
                        .map(|w| Problem::FullScreen { window: label(w) }),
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
                    SpatireError::DisplayNotFound {
                        display: index as u32 + 1,
                    }
                })?,
            )
        } else {
            None
        };
        let mut created = 0;
        let bridged = if space_ops::bridged_available() {
            (0..missing)
                .try_for_each(|_| {
                    space_ops::create_desktop_bridged(&display.display, BRIDGED_WAIT)
                        .map(|_| created += 1)
                })
                .err()
        } else {
            Some(BRIDGED_MISSING.to_owned())
        };
        outcome.created_desktops += created;
        let Some(detail) = bridged else {
            continue;
        };
        outcome
            .problems
            .push(Problem::DesktopsAddedInMissionControl { detail });
        let before = skylight::displays()
            .iter()
            .map(|d| d.spaces.len())
            .sum::<usize>();
        let added = mission_control::add_desktops(display_id, missing - created as usize);
        let after = skylight::displays()
            .iter()
            .map(|d| d.spaces.len())
            .sum::<usize>();
        outcome.created_desktops += after.saturating_sub(before) as u32;
        added.map_err(|detail| SpatireError::AddDesktopsFailed { detail })?;
    }
    Ok(())
}

/// Puts each display's desktops in their saved order: saved desktops first, desktops added since
/// the save behind them, fullscreen Spaces where they are. Only bridged moves are used; nothing
/// else reorders desktops without the pointer.
fn reorder_desktops(snapshot: &Snapshot, dry_run: bool, outcome: &mut RestoreOutcome) {
    let live = skylight::displays();
    let picked = pick_displays(snapshot, &live);
    let mut moved = BTreeSet::new();
    for (index, (saved, display)) in snapshot.displays.iter().zip(picked).enumerate() {
        let Some(display) = display else {
            continue;
        };
        let spaces = live_spaces(display);
        let mapping = matching::map_spaces(&saved.spaces, &spaces);
        let saved_order: Vec<u64> = saved
            .spaces
            .iter()
            .zip(&mapping.targets)
            .filter(|(s, _)| s.kind == SpaceKind::Desktop)
            .filter_map(|(_, t)| *t)
            .collect();
        let moves = matching::desktop_moves(&spaces, &saved_order);
        if moves.is_empty() {
            continue;
        }
        let number = index as u32 + 1;
        if dry_run {
            outcome
                .planned
                .push(format!("reorder the desktops of display {number}"));
            continue;
        }
        if !space_ops::bridged_available() {
            outcome.problems.push(Problem::DesktopsNotReordered {
                display: number,
                detail: BRIDGED_MISSING.to_owned(),
            });
            continue;
        }
        for step in moves {
            match space_ops::move_desktop_bridged(
                step.space,
                &display.display,
                step.index,
                BRIDGED_WAIT,
            ) {
                Ok(()) => {
                    moved.insert(step.space);
                }
                Err(detail) => {
                    outcome.problems.push(Problem::DesktopsNotReordered {
                        display: number,
                        detail,
                    });
                    break;
                }
            }
        }
    }
    outcome.reordered_desktops += moved.len() as u32;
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
fn go_to(space: u64) -> Result<(), Reason> {
    if skylight::visible_spaces().contains(&space) {
        return Ok(());
    }
    let number = skylight::desktop_number(space).ok_or(Reason::DesktopGone)?;
    if number > MAX_SHORTCUT_DESKTOP {
        return Err(Reason::NoShortcut {
            desktop: number as u32,
        });
    }
    space_ops::switch_with_hot_key(number)?;
    if !wait_until_visible(space, Duration::from_secs(2)) {
        return Err(Reason::DesktopDidNotAppear {
            desktop: number as u32,
        });
    }
    sleep(Duration::from_millis(350));
    Ok(())
}

/// Measured on macOS 27.2: an app numbers a window for remote tokens only once it has handed it
/// to some accessibility client, so a window nobody asked about while its desktop was on screen
/// cannot be reached from another desktop. Showing its desktop lists it in AXWindows. A desktop
/// that cannot be shown is reported as such rather than as a window accessibility hides.
fn element_for(window: &LiveWindow) -> Result<CFRetained<AXUIElement>, Reason> {
    if let Some(element) = &window.element {
        return Ok(element.clone());
    }
    let listed = || {
        ax::windows(window.pid)
            .into_iter()
            .find(|w| w.window_id == Some(window.window_id))
            .map(|w| w.element)
    };
    if let Some(element) = listed() {
        return Ok(element);
    }
    // Where the window is now, which after a move is not where the inventory found it.
    let space = skylight::spaces_for_window(window.window_id)
        .first()
        .copied();
    if let Some(space) = space
        && !skylight::visible_spaces().contains(&space)
    {
        go_to(space)?;
        if let Some(element) = listed() {
            return Ok(element);
        }
    }
    Err(not_accessible(window))
}

/// Whether the window server draws `window_id` on screen within `timeout`.
fn wait_until_on_screen(window_id: u32, timeout: Duration) -> bool {
    let started = Instant::now();
    while started.elapsed() < timeout {
        let on_screen = windows::all_window_info().into_iter().any(|w| {
            w["kCGWindowNumber"].as_u64() == Some(u64::from(window_id))
                && w["kCGWindowIsOnscreen"].as_bool() == Some(true)
        });
        if on_screen {
            return true;
        }
        sleep(Duration::from_millis(50));
    }
    false
}

/// Says which windows the app does list, to tell an app that hides a window from one that
/// lists it under another id.
fn not_accessible(window: &LiveWindow) -> Reason {
    let listed: Vec<String> = ax::windows(window.pid)
        .iter()
        .map(|w| {
            w.window_id
                .map_or_else(|| "no id".to_owned(), |id| id.to_string())
        })
        .collect();
    let desktops = |spaces: &[u64]| {
        spaces
            .iter()
            .map(|s| skylight::desktop_number(*s).map_or("?".into(), |n| n.to_string()))
            .collect::<Vec<_>>()
            .join(", ")
    };
    Reason::NotAccessible {
        detail: format!(
            "window {} on desktop {} was not found by the scan of all desktops; desktop {} is on screen, where the app lists {} window(s): [{}]",
            window.window_id,
            desktops(&skylight::spaces_for_window(window.window_id)),
            desktops(&skylight::visible_spaces()),
            listed.len(),
            listed.join(", ")
        ),
    }
}

/// Where the window server has `window_id` now; outside Mission Control that is its frame.
fn current_frame(window_id: u32) -> Option<Rect> {
    windows::all_window_info()
        .into_iter()
        .find(|w| w["kCGWindowNumber"].as_u64() == Some(u64::from(window_id)))
        .and_then(|w| {
            let b = &w["kCGWindowBounds"];
            Some(Rect {
                x: b["X"].as_f64()?,
                y: b["Y"].as_f64()?,
                width: b["Width"].as_f64()?,
                height: b["Height"].as_f64()?,
            })
        })
}

/// Mission Control's id for the display holding `target`; None when there is only one display,
/// where Mission Control needs none.
fn mission_control_display(target: u64) -> Result<Option<u32>, Reason> {
    let displays = skylight::displays();
    if displays.len() < 2 {
        return Ok(None);
    }
    let (display, _) = skylight::locate(target).ok_or(Reason::TargetDesktopGone)?;
    skylight::display_id_for_uuid(&display.display)
        .map(Some)
        .ok_or_else(|| Reason::from("Mission Control has no id for the target's display"))
}

/// Carries a window to desktop `target`. Dragging its title bar while switching desktops comes
/// first where it can work: measured on macOS 27.2 it took 1.5–2.2 s a window against 3.1–4.4 s
/// for dragging its thumbnail in Mission Control, at any distance. Mission Control comes first for
/// a minimized window (no title bar on screen), a hidden app's window (bringing it to the front
/// would show the app), a move to another display (not measured; restore-spaces reports title-bar
/// drags there leave the window on its old desktop) and desktops past the shortcuts. Either one
/// falls back to the other.
fn move_window(window: &LiveWindow, target: u64) -> Result<(), Reason> {
    let source = *window.spaces.first().ok_or(Reason::OnNoDesktop)?;
    if !title_bar_first(window, source, target) {
        return mission_control_then_title_bar(window, source, target);
    }
    mission_control::ensure_closed().map_err(Reason::from)?;
    let dragged = match move_by_title_bar(window, target) {
        Ok(()) => return Ok(()),
        Err(reason) => reason,
    };
    // The drag may have let go of the window on another desktop.
    let now = LiveWindow {
        spaces: skylight::spaces_for_window(window.window_id),
        ..window.clone()
    };
    if now.spaces == [target] {
        return Ok(());
    }
    let source = *now.spaces.first().ok_or(Reason::OnNoDesktop)?;
    match carry_in_mission_control(&now, source, target) {
        Ok(()) => Ok(()),
        Err(mission_control::CarryError::Failed(reason)) => Err(reason),
        Err(mission_control::CarryError::Unavailable(unavailable)) => Err(Reason::Other {
            detail: format!("{dragged}; Mission Control could not be used either: {unavailable}"),
        }),
    }
}

fn title_bar_first(window: &LiveWindow, source: u64, target: u64) -> bool {
    let display = |space| skylight::locate(space).map(|(d, _)| d.display);
    let has_shortcut =
        |space| skylight::desktop_number(space).is_some_and(|n| n <= MAX_SHORTCUT_DESKTOP);
    !window.minimized
        && !apps::is_hidden(window.pid)
        && display(source).is_some()
        && display(source) == display(target)
        && has_shortcut(source)
        && has_shortcut(target)
}

/// Carries a window by dragging its thumbnail in Mission Control onto the desktop, and by its
/// title bar when Mission Control cannot be used for it; the thumbnail drag needs no
/// accessibility and keeps the frame.
fn mission_control_then_title_bar(
    window: &LiveWindow,
    source: u64,
    target: u64,
) -> Result<(), Reason> {
    let unavailable = match carry_in_mission_control(window, source, target) {
        Ok(()) => return Ok(()),
        Err(mission_control::CarryError::Failed(reason)) => return Err(reason),
        Err(mission_control::CarryError::Unavailable(reason)) => reason,
    };
    mission_control::ensure_closed().map_err(Reason::from)?;
    move_by_title_bar(window, target).map_err(|reason| match reason {
        Reason::NoGrabSpot | Reason::DidNotFollowDrag => Reason::Other {
            detail: format!("{reason}; Mission Control could not be used either: {unavailable}"),
        },
        other => other,
    })
}

fn carry_in_mission_control(
    window: &LiveWindow,
    source: u64,
    target: u64,
) -> Result<(), mission_control::CarryError> {
    use mission_control::CarryError::{Failed, Unavailable};
    let display_id = mission_control_display(target).map_err(Unavailable)?;
    // Mission Control only shows the windows of the desktop on screen, and switching desktops
    // while it is open is not reliable.
    if !skylight::visible_spaces().contains(&source) {
        mission_control::ensure_closed().map_err(|e| Unavailable(e.into()))?;
        go_to(source).map_err(Unavailable)?;
    }
    // Measured on macOS 27.2: Mission Control leaves out every window of a hidden app, and
    // showing the app without bringing it to the front is enough to get them in. `restore`
    // hides it again at the end.
    if apps::is_hidden(window.pid) {
        mission_control::ensure_closed().map_err(|e| Unavailable(e.into()))?;
        if !apps::set_hidden(window.pid, false, HIDDEN_APP_WAIT)
            || (!window.minimized && !wait_until_on_screen(window.window_id, HIDDEN_APP_WAIT))
        {
            return Err(Unavailable(Reason::AppStayedHidden));
        }
    }
    // A minimized window has no thumbnail.
    let element = if window.minimized {
        mission_control::ensure_closed().map_err(|e| Unavailable(e.into()))?;
        let element = element_for(window).map_err(Unavailable)?;
        set_minimized(&element, false).map_err(Unavailable)?;
        Some(element)
    } else {
        None
    };
    let carried = mission_control::open()
        .map_err(|e| Unavailable(e.into()))
        .and_then(|()| {
            mission_control::carry_window(display_id, window.pid, window.window_id, target)
        });
    if carried.is_err()
        && let Some(element) = &element
    {
        // Leave it as it was found rather than open on the wrong desktop; minimizing is tried
        // even when Mission Control will not close.
        let closed = mission_control::ensure_closed();
        let minimized = set_minimized(element, true);
        closed.map_err(|e| Failed(e.into()))?;
        minimized.map_err(Failed)?;
    }
    carried
}

fn move_by_title_bar(window: &LiveWindow, target: u64) -> Result<(), Reason> {
    let source = *window.spaces.first().ok_or(Reason::OnNoDesktop)?;
    let target_number = skylight::desktop_number(target).ok_or(Reason::TargetDesktopGone)?;
    if target_number > MAX_SHORTCUT_DESKTOP {
        return Err(Reason::NoShortcut {
            desktop: target_number as u32,
        });
    }
    go_to(source)?;
    let element = element_for(window)?;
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
) -> Result<(), Reason> {
    match ax::raise(window.pid, element) {
        AXError::Success => {}
        err => {
            return Err(Reason::CouldNotRaise {
                detail: format!("{err:?}"),
            });
        }
    }
    sleep(Duration::from_millis(250));
    let frame = ax::frame(element).ok_or(Reason::NoFrame)?;
    let handle = ax::drag_handle(window.window_id, frame, apps::is_electron(window.pid))
        .ok_or(Reason::NoGrabSpot)?;
    space_ops::move_with_drag(window.window_id, handle, target_number).map_err(|e| match e {
        space_ops::DragError::NotGrabbed => Reason::DidNotFollowDrag,
        space_ops::DragError::Failed(detail) => Reason::from(detail),
    })?;
    if space_ops::wait_until_on_space(window.window_id, target, Duration::from_millis(1500)) {
        Ok(())
    } else {
        Err(Reason::DidNotFollowDrag)
    }
}

/// Minimizes or brings back a window and waits until it reports the new state.
fn set_minimized(element: &AXUIElement, minimized: bool) -> Result<(), Reason> {
    if ax::bool_attribute(element, "AXMinimized") == Some(minimized) {
        return Ok(());
    }
    match ax::set_bool(element, "AXMinimized", minimized) {
        AXError::Success => {}
        err => {
            return Err(Reason::CouldNotChangeMinimizing {
                detail: format!("{err:?}"),
            });
        }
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
        Reason::DidNotMinimize
    } else {
        Reason::DidNotUnminimize
    })
}

/// Sets the saved frame and minimized state. A window accessibility cannot reach on its desktop,
/// or a minimized one there, is brought to the desktop on screen with a bridged move for this and
/// sent back, so the screen does not switch.
fn place(window: &LiveWindow, saved: &WindowSnapshot, minimized: bool) -> Result<(), Reason> {
    let (element, away) = element_for_placing(window, minimized)?;
    let placed = set_frame(&element, saved);
    let Some(space) = away else {
        return placed;
    };
    let sent_back = space_ops::move_windows_bridged(&[window.window_id], space, BRIDGED_WAIT)
        .map_err(Reason::from)
        .and_then(|left| {
            left.is_empty().then_some(()).ok_or_else(|| {
                Reason::from("the window was brought to the desktop on screen to be placed and did not go back")
            })
        });
    placed.and(sent_back)
}

/// Like `element_for`, but reaches a window on another desktop by bringing it to the desktop on
/// screen instead of switching to its desktop. Returns where to send it back.
///
/// Measured on macOS 27.2: bringing back a minimized window on another desktop through
/// accessibility switches the screen to that desktop, so such a window is brought over too.
fn element_for_placing(
    window: &LiveWindow,
    minimized: bool,
) -> Result<(CFRetained<AXUIElement>, Option<u64>), Reason> {
    let listed = || {
        ax::windows(window.pid)
            .into_iter()
            .find(|w| w.window_id == Some(window.window_id))
            .map(|w| w.element)
    };
    let space = skylight::spaces_for_window(window.window_id)
        .first()
        .copied();
    let away = space.and_then(|space| {
        let (display, _) = skylight::locate(space)?;
        (display.current != space).then_some((space, display.current))
    });
    let reachable = || window.element.clone().or_else(listed);
    if (away.is_none() || !minimized)
        && let Some(element) = reachable()
    {
        return Ok((element, None));
    }
    let Some((space, current)) = away.filter(|_| space_ops::bridged_available()) else {
        return element_for(window).map(|e| (e, None));
    };
    let left = space_ops::move_windows_bridged(&[window.window_id], current, BRIDGED_WAIT)
        .map_err(Reason::from)?;
    if !left.is_empty() {
        return Err(Reason::from(
            "the window did not come to the desktop on screen to be placed",
        ));
    }
    if let Some(element) = reachable() {
        return Ok((element, Some(space)));
    }
    // Leave it where it was rather than on the wrong desktop.
    let unreachable = not_accessible(window);
    match space_ops::move_windows_bridged(&[window.window_id], space, BRIDGED_WAIT) {
        Ok(left) if left.is_empty() => Err(unreachable),
        Ok(_) => Err(Reason::from(format!(
            "{unreachable}; it was brought to the desktop on screen and did not go back"
        ))),
        Err(e) => Err(Reason::from(format!(
            "{unreachable}; sending it back failed: {e}"
        ))),
    }
}

fn set_frame(element: &AXUIElement, saved: &WindowSnapshot) -> Result<(), Reason> {
    // A minimized window ignores frame changes until it is back.
    set_minimized(element, false)?;
    let size = CGSize {
        width: saved.frame.width,
        height: saved.frame.height,
    };
    // Size, position, size: a window near a screen edge may refuse the position until it is
    // small enough, and the first size may be clamped by the old position.
    ax::set_size(element, size);
    ax::set_position(
        element,
        CGPoint {
            x: saved.frame.x,
            y: saved.frame.y,
        },
    );
    ax::set_size(element, size);
    let now = ax::frame(element);
    // Put back the saved minimized state whatever the frame turned out to be.
    set_minimized(element, saved.minimized)?;
    let now = now.ok_or(Reason::NoFrame)?;
    let now = Rect {
        x: now.origin.x,
        y: now.origin.y,
        width: now.size.width,
        height: now.size.height,
    };
    if now.distance(&saved.frame) <= PLACEMENT_TOLERANCE {
        Ok(())
    } else {
        Err(Reason::EndedAt {
            x: now.x,
            y: now.y,
            width: now.width,
            height: now.height,
        })
    }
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
            outcome
                .problems
                .push(Problem::FinderUnavailable { detail: e });
            None
        }
    }
}

/// Opens a Finder window on `path` on the desktop on screen and returns it once accessibility
/// can act on it; the move step carries it to its desktop.
fn reopen_finder_window(path: &str, app_name: &str) -> Result<LiveWindow, Reason> {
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
                app_name: app_name.to_owned(),
                title: w.title,
                frame: Rect {
                    x: frame.origin.x,
                    y: frame.origin.y,
                    width: frame.size.width,
                    height: frame.size.height,
                },
                minimized: false,
                // Measured to be the desktop on screen.
                spaces: skylight::spaces_for_window(id),
                element: Some(w.element),
            });
        }
        sleep(Duration::from_millis(50));
    }
    Err(Reason::NewWindowDidNotAppear)
}

/// Ordinary-sized windows of the given processes, for telling when a launch has settled. Sorted,
/// so windows trading places in front-to-back order do not count as a change.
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
        .collect::<BTreeSet<_>>()
        .into_iter()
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
                outcome.problems.push(Problem::NotLaunched {
                    app: name,
                    reason: LaunchFailure::NotInstalled,
                });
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
                outcome.problems.push(Problem::NotLaunched {
                    app: name,
                    reason: e,
                });
                skipped.insert(bundle_id);
            }
        }
    }
    if pids.is_empty() {
        return skipped;
    }
    // Measured: Calculator and TextEdit (restoring two documents) list their windows within
    // 0.5 s, all on the desktop on screen; apps that are slower or swap a splash window for the
    // main one are why the wait looks for quiet rather than a count. An app that quit right away
    // is not waited for.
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
        if quiet_since.elapsed() >= LAUNCH_QUIET && !pids.iter().any(|p| apps::still_launching(*p))
        {
            return skipped;
        }
    }
    outcome.problems.push(Problem::LaunchTimedOut {
        seconds: LAUNCH_WAIT.as_secs() as u32,
    });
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
    mission_control::ensure_closed()
        .map_err(|detail| SpatireError::MissionControlStuck { detail })?;
    // Every display has at least one desktop, so none means the window server did not answer.
    if !skylight::displays()
        .iter()
        .flat_map(|d| &d.spaces)
        .any(|s| SpaceKind::from_type(s.kind) == SpaceKind::Desktop)
    {
        return Err(SpatireError::LayoutUnreadable {
            detail: "the window server listed no desktops".into(),
        });
    }
    let mut outcome = RestoreOutcome::default();
    let visible_before = skylight::visible_spaces();
    let pointer_before = space_ops::pointer_location();
    let same_boot = snapshot.boot_time.is_some() && snapshot.boot_time == boot::boot_time();
    add_missing_desktops(snapshot, dry_run, &mut outcome)?;
    reorder_desktops(snapshot, dry_run, &mut outcome);

    let live_displays = skylight::displays();
    let wanted = targets(snapshot, &live_displays, &mut outcome);
    // Launched before the inventory so their windows are in it; they open on the desktop on
    // screen and the move step carries them from there.
    let not_launched = if launch_apps {
        launch_closed_apps(&wanted, dry_run, &mut outcome)
    } else {
        BTreeSet::new()
    };
    let inventory = inventory::live_windows()?;
    outcome.problems.extend(
        inventory
            .slow_apps
            .iter()
            .map(|app| Problem::SlowApp { app: app.clone() }),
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
            // Finder could not be asked (FinderUnavailable says so once): asking it to open each
            // window would only repeat that failure.
            Some(_) if reopen_finder_windows && saved.bundle_id == FINDER && folders.is_none() => {
                continue;
            }
            Some(path) if reopen_finder_windows && saved.bundle_id == FINDER => path,
            // Already reported (not installed) or planned (dry-run launch).
            _ if not_launched.contains(&saved.bundle_id) => continue,
            _ => {
                outcome.problems.push(Problem::NotOpen {
                    window: label(&saved),
                });
                continue;
            }
        };
        if !std::path::Path::new(path).is_dir() {
            outcome.problems.push(Problem::FolderGone {
                window: label(&saved),
                path: path.clone(),
            });
            continue;
        }
        if dry_run {
            outcome.planned.push(format!(
                "open a Finder window on {path} on desktop {}",
                skylight::desktop_number(target).map_or("?".into(), |n| n.to_string())
            ));
            continue;
        }
        match reopen_finder_window(path, &saved.app_name) {
            Ok(window) => {
                outcome.reopened_windows += 1;
                reopened.push((saved, target, window));
            }
            Err(e) => outcome.problems.push(Problem::CouldNotReopen {
                window: label(&saved),
                reason: e,
            }),
        }
    }
    pairs.extend(reopened.iter().map(|(s, t, w)| (s.clone(), *t, w)));
    // Moving shows a hidden app (Mission Control leaves its windows out, and bringing a window to
    // the front for a title-bar drag shows its app too).
    let hidden_before: BTreeSet<(i32, String)> = pairs
        .iter()
        .filter(|(_, _, w)| apps::is_hidden(w.pid))
        .map(|(_, _, w)| (w.pid, w.app_name.clone()))
        .collect();

    // How each window reached its desktop: a bridged move keeps the frame and minimizing, the
    // fallbacks do not.
    let mut moved = vec![Moved::No; pairs.len()];
    let mut stuck = vec![false; pairs.len()];
    // A window made full screen since the save was put there on purpose; carrying it out would
    // fail (measured on macOS 27.2: Mission Control shows no thumbnail and its title bar is hidden)
    // and placing it would fight the full-screen frame.
    let full_screen: BTreeSet<u64> = live_displays
        .iter()
        .flat_map(|d| &d.spaces)
        .filter(|s| SpaceKind::from_type(s.kind) == SpaceKind::Fullscreen)
        .map(|s| s.id)
        .collect();
    for (i, (saved, _, window)) in pairs.iter().enumerate() {
        if window.spaces.iter().any(|s| full_screen.contains(s)) {
            stuck[i] = true;
            outcome.problems.push(Problem::NowFullScreen {
                window: label(saved),
            });
        }
    }
    let to_move: Vec<usize> = (0..pairs.len())
        .filter(|&i| !stuck[i] && pairs[i].2.spaces != [pairs[i].1])
        .collect();
    if dry_run {
        for &i in &to_move {
            let (saved, target, _) = &pairs[i];
            outcome.planned.push(format!(
                "move {} to desktop {}",
                label(saved),
                skylight::desktop_number(*target).map_or("?".into(), |n| n.to_string())
            ));
        }
    }
    let mut fallback: Vec<(usize, String)> = Vec::new();
    if !dry_run {
        let bridged = space_ops::bridged_available();
        let mut by_target: Vec<(u64, Vec<usize>)> = Vec::new();
        for &i in &to_move {
            let target = pairs[i].1;
            match by_target.iter_mut().find(|(t, _)| *t == target) {
                Some((_, group)) => group.push(i),
                None => by_target.push((target, vec![i])),
            }
        }
        for (target, group) in by_target {
            let ids: Vec<u32> = group.iter().map(|&i| pairs[i].2.window_id).collect();
            let pending = if bridged {
                space_ops::move_windows_bridged(&ids, target, BRIDGED_WAIT)
            } else {
                Err(BRIDGED_MISSING.to_owned())
            };
            for i in group {
                match &pending {
                    Ok(left) if !left.contains(&pairs[i].2.window_id) => {
                        outcome.moved_windows += 1;
                        moved[i] = Moved::Bridged;
                    }
                    Ok(_) => fallback.push((
                        i,
                        format!(
                            "the window did not arrive within {} s",
                            BRIDGED_WAIT.as_secs()
                        ),
                    )),
                    Err(detail) => fallback.push((i, detail.clone())),
                }
            }
        }
    }
    // Windows from the same desktop are carried in one visit to it.
    fallback.sort_by_key(|(i, _)| pairs[*i].2.spaces.first().copied());
    for (i, detail) in fallback {
        let (saved, target, window) = &pairs[i];
        // A bridged move that timed out may still have landed meanwhile.
        let now = LiveWindow {
            spaces: skylight::spaces_for_window(window.window_id),
            ..(*window).clone()
        };
        if now.spaces == [*target] {
            outcome.moved_windows += 1;
            moved[i] = Moved::Bridged;
            continue;
        }
        outcome.problems.push(Problem::MovedBySwitching {
            window: label(saved),
            detail,
        });
        match move_window(&now, *target) {
            Ok(()) => {
                outcome.moved_windows += 1;
                moved[i] = Moved::Carried;
            }
            Err(e) => {
                stuck[i] = true;
                outcome.problems.push(Problem::CouldNotMove {
                    window: label(saved),
                    reason: e,
                });
            }
        }
    }
    // A failure here is returned only after the hidden apps and the desktops on screen are put
    // back, which moving changed.
    let closed = mission_control::ensure_closed();
    let placeable = if closed.is_ok() { &pairs[..] } else { &[][..] };

    for (i, (saved, _, window)) in placeable.iter().enumerate() {
        // The saved frame belongs to the other desktop's arrangement; applying it here would
        // pile the window onto whatever this desktop holds.
        if stuck[i] {
            continue;
        }
        // Carrying brings a minimized window back, and a title-bar drag leaves the window wherever
        // the drag let go; a thumbnail drag and a bridged move keep the frame, and a bridged move
        // keeps the window minimized.
        let (frame, minimized) = match moved[i] {
            Moved::Carried => (current_frame(window.window_id), false),
            Moved::No | Moved::Bridged => (Some(window.frame), window.minimized),
        };
        let in_place =
            minimized == saved.minimized && frame.is_some_and(|f| f.distance(&saved.frame) <= 1.0);
        if in_place {
            continue;
        }
        if dry_run {
            outcome.planned.push(format!("place {}", label(saved)));
            continue;
        }
        match place(window, saved, minimized) {
            Ok(()) => outcome.placed_windows += 1,
            Err(e) => outcome.problems.push(Problem::CouldNotPlace {
                window: label(saved),
                reason: e,
            }),
        }
    }

    if !dry_run {
        for (pid, app) in hidden_before {
            if !apps::is_hidden(pid) && !apps::set_hidden(pid, true, HIDDEN_APP_WAIT) {
                outcome.problems.push(Problem::StillShown { app });
            }
        }
        // Return each display to what it was showing.
        for space in visible_before {
            if skylight::visible_spaces().contains(&space) {
                continue;
            }
            let result = if skylight::desktop_number(space).is_some() {
                go_to(space)
            } else {
                Err(Reason::FullScreenNoShortcut)
            };
            if let Err(e) = result {
                outcome.problems.push(Problem::CouldNotReturn { reason: e });
            }
        }
        // The drags left the pointer over a title bar or the Spaces bar.
        if let Some(point) = pointer_before
            && let Err(e) = space_ops::put_pointer(point)
        {
            // Nothing for the person to act on beyond moving the mouse; left for diagnosis.
            eprintln!("spatire: {e}");
        }
    }
    closed.map_err(|detail| SpatireError::MissionControlStuck { detail })?;
    Ok(outcome)
}
