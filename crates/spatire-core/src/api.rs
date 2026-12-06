//! What the app calls through UniFFI. Every call blocks: the app calls from a background task.

use std::sync::{Mutex, MutexGuard, PoisonError};

use objc2_application_services::{AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt};
use objc2_core_foundation::{CFBoolean, CFDictionary};

use crate::error::SpatireError;
use crate::model::Snapshot;
use crate::report::{Problem, SaveWarning};
use crate::sys::private::private;
use crate::sys::{ax, dock_prefs, mission_control};
use crate::{capture, restore, store};

/// Saving and restoring both drive the screen; two at once would fight over it.
static BUSY: Mutex<()> = Mutex::new(());

/// The lock guards no data, so a panic in an earlier call leaves nothing inconsistent behind.
fn busy() -> MutexGuard<'static, ()> {
    BUSY.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct SaveSummary {
    /// Seconds since the Unix epoch.
    pub saved_at: i64,
    pub desktops: u32,
    pub windows: u32,
    pub warnings: Vec<SaveWarning>,
    /// macOS moves desktops around on its own while this is on, so the saved order drifts.
    pub desktops_reorder_automatically: bool,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct RestoreReport {
    pub created_desktops: u32,
    pub moved_windows: u32,
    pub placed_windows: u32,
    pub reopened_windows: u32,
    pub launched_apps: u32,
    pub problems: Vec<Problem>,
    pub planned: Vec<String>,
}

/// Checked before anything is read or changed, so a later call cannot stop halfway.
fn require_system_functions() -> Result<(), SpatireError> {
    let missing = private().missing_required();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(SpatireError::SystemFunctionsMissing {
            names: missing.join(", "),
        })
    }
}

fn summary(snapshot: &Snapshot, warnings: Vec<SaveWarning>) -> SaveSummary {
    SaveSummary {
        saved_at: snapshot.saved_at,
        desktops: snapshot.desktop_count() as u32,
        windows: snapshot.window_count() as u32,
        warnings,
        desktops_reorder_automatically: dock_prefs::reorders_desktops(),
    }
}

#[uniffi::export]
pub fn accessibility_trusted() -> bool {
    ax::is_trusted()
}

/// Shows the system prompt that leads to the Accessibility settings when not yet trusted.
#[uniffi::export]
pub fn request_accessibility() -> bool {
    let options = CFDictionary::from_slices(
        &[unsafe { kAXTrustedCheckOptionPrompt }],
        &[CFBoolean::new(true)],
    );
    unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) }
}

#[uniffi::export]
pub fn save_current_layout() -> Result<SaveSummary, SpatireError> {
    let _busy = busy();
    require_system_functions()?;
    // Without accessibility the windows of other desktops cannot be told apart from helper
    // windows, so a save would be silently incomplete.
    if !ax::is_trusted() {
        return Err(SpatireError::AccessibilityDenied);
    }
    // Frames read while Mission Control is open are its thumbnails, not the windows.
    mission_control::ensure_closed()
        .map_err(|detail| SpatireError::MissionControlStuck { detail })?;
    let captured = capture::capture()?;
    store::save(&captured.snapshot, &store::default_path())?;
    Ok(summary(&captured.snapshot, captured.warnings))
}

/// The layout on disk, or `None` when nothing was saved yet.
#[uniffi::export]
pub fn saved_layout_info() -> Result<Option<SaveSummary>, SpatireError> {
    match store::load(&store::default_path()) {
        Ok(snapshot) => Ok(Some(summary(&snapshot, Vec::new()))),
        Err(SpatireError::NothingSaved) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Turns off "Automatically rearrange Spaces based on most recent use" and restarts the Dock.
/// Desktops and the windows on them stay as they are.
#[uniffi::export]
pub fn turn_off_desktop_reordering() -> Result<(), SpatireError> {
    let _busy = busy();
    dock_prefs::turn_off_reordering().map_err(|detail| SpatireError::DockSettings { detail })
}

#[uniffi::export]
pub fn restore_saved_layout(
    dry_run: bool,
    reopen_finder_windows: bool,
    launch_apps: bool,
) -> Result<RestoreReport, SpatireError> {
    let _busy = busy();
    require_system_functions()?;
    let snapshot = store::load(&store::default_path())?;
    let outcome = restore::restore(&snapshot, dry_run, reopen_finder_windows, launch_apps)?;
    Ok(RestoreReport {
        created_desktops: outcome.created_desktops,
        moved_windows: outcome.moved_windows,
        placed_windows: outcome.placed_windows,
        reopened_windows: outcome.reopened_windows,
        launched_apps: outcome.launched_apps,
        problems: outcome.problems,
        planned: outcome.planned,
    })
}
