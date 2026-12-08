//! What the app calls through UniFFI. Every call blocks: the app calls from a background task.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use objc2_application_services::{AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt};
use objc2_core_foundation::{CFBoolean, CFDictionary};

use crate::error::SpatireError;
use crate::model::Snapshot;
use crate::report::{Problem, SaveWarning};
use crate::store::Store;
use crate::sys::private::private;
use crate::sys::{ax, boot, dock_prefs, mission_control, windows};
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
    pub reordered_desktops: u32,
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

#[derive(Debug, Clone, uniffi::Record)]
pub struct PresetInfo {
    pub id: u64,
    pub name: String,
    /// Seconds since the Unix epoch; `None` when a layout carried over from an earlier version
    /// cannot be read.
    pub saved_at: Option<i64>,
}

impl From<store::PresetEntry> for PresetInfo {
    fn from(entry: store::PresetEntry) -> Self {
        PresetInfo {
            id: entry.id,
            name: entry.name,
            saved_at: entry.saved_at,
        }
    }
}

/// Where a save goes.
#[derive(Debug, Clone, uniffi::Enum)]
pub enum SaveTarget {
    NewPreset { name: String },
    Preset { id: u64 },
}

fn capture_for_save() -> Result<capture::Capture, SpatireError> {
    require_system_functions()?;
    // Without accessibility the windows of other desktops cannot be told apart from helper
    // windows, so a save would be silently incomplete.
    if !ax::is_trusted() {
        return Err(SpatireError::AccessibilityDenied);
    }
    // Frames read while Mission Control is open are its thumbnails, not the windows.
    mission_control::ensure_closed()
        .map_err(|detail| SpatireError::MissionControlStuck { detail })?;
    capture::capture()
}

#[uniffi::export]
pub fn save_current_layout(target: SaveTarget) -> Result<SaveSummary, SpatireError> {
    let _busy = busy();
    let store = Store::default_location();
    // Checked before the capture, which takes seconds and drives the screen.
    match &target {
        SaveTarget::NewPreset { name } => {
            store.check_name(name, None)?;
        }
        SaveTarget::Preset { id } => {
            store.entry(*id)?;
        }
    }
    let captured = capture_for_save()?;
    match &target {
        SaveTarget::NewPreset { name } => store.save_new(name, &captured.snapshot)?,
        SaveTarget::Preset { id } => store.overwrite(*id, &captured.snapshot)?,
    };
    Ok(summary(&captured.snapshot, captured.warnings))
}

/// Turns the single layout earlier versions saved into a preset called `name`; does nothing
/// once presets exist.
#[uniffi::export]
pub fn migrate_saved_layout(name: String) -> Result<(), SpatireError> {
    Store::default_location().migrate_legacy(&name)
}

#[uniffi::export]
pub fn list_presets() -> Result<Vec<PresetInfo>, SpatireError> {
    Ok(Store::default_location()
        .list()?
        .into_iter()
        .map(PresetInfo::from)
        .collect())
}

#[uniffi::export]
pub fn rename_preset(id: u64, name: String) -> Result<(), SpatireError> {
    Store::default_location().rename(id, &name)
}

#[uniffi::export]
pub fn delete_preset(id: u64) -> Result<(), SpatireError> {
    Store::default_location().delete(id)
}

/// When the Mac started, in seconds since the Unix epoch.
#[uniffi::export]
pub fn boot_time() -> Option<i64> {
    boot::boot_time()
}

/// Waits until the set of app windows has not changed for `quiet_seconds`, for at most
/// `timeout_seconds`. Returns false on timeout.
#[uniffi::export]
pub fn wait_for_windows_to_settle(quiet_seconds: u32, timeout_seconds: u32) -> bool {
    windows::wait_until_quiet(
        Duration::from_secs(quiet_seconds.into()),
        Duration::from_secs(timeout_seconds.into()),
    )
}

/// Turns off "Automatically rearrange Spaces based on most recent use" and restarts the Dock.
/// Desktops and the windows on them stay as they are.
#[uniffi::export]
pub fn turn_off_desktop_reordering() -> Result<(), SpatireError> {
    let _busy = busy();
    dock_prefs::turn_off_reordering().map_err(|detail| SpatireError::DockSettings { detail })
}

#[uniffi::export]
pub fn restore_preset(
    id: u64,
    dry_run: bool,
    reopen_finder_windows: bool,
    launch_apps: bool,
) -> Result<RestoreReport, SpatireError> {
    let _busy = busy();
    require_system_functions()?;
    let snapshot = Store::default_location().load(id)?;
    let outcome = restore::restore(&snapshot, dry_run, reopen_finder_windows, launch_apps)?;
    Ok(RestoreReport {
        created_desktops: outcome.created_desktops,
        reordered_desktops: outcome.reordered_desktops,
        moved_windows: outcome.moved_windows,
        placed_windows: outcome.placed_windows,
        reopened_windows: outcome.reopened_windows,
        launched_apps: outcome.launched_apps,
        problems: outcome.problems,
        planned: outcome.planned,
    })
}
