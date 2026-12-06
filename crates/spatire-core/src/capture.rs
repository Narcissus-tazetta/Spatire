use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::SpatireError;
use crate::inventory::live_windows;
use crate::model::{
    DisplaySnapshot, SNAPSHOT_VERSION, Snapshot, SpaceKind, SpaceSnapshot, WindowSnapshot,
};
use crate::report::SaveWarning;
use crate::sys::{boot, finder, skylight};

#[derive(Debug)]
pub struct Capture {
    pub snapshot: Snapshot,
    /// Things that were left out and why, for the person to see.
    pub warnings: Vec<SaveWarning>,
}

pub fn capture() -> Result<Capture, SpatireError> {
    let mut warnings = Vec::new();
    let inventory = live_windows()?;
    warnings.extend(
        inventory
            .slow_apps
            .iter()
            .map(|app| SaveWarning::SlowApp { app: app.clone() }),
    );
    let windows = inventory.windows;
    let finder_paths = match finder::windows() {
        Ok(list) => list
            .into_iter()
            .filter_map(|w| Some((w.finder_id as u32, w.path?)))
            .collect(),
        Err(e) => {
            warnings.push(SaveWarning::FinderFoldersNotSaved { detail: e });
            Vec::new()
        }
    };

    let displays: Vec<DisplaySnapshot> = skylight::displays()
        .into_iter()
        .map(|display| DisplaySnapshot {
            uuid: display.display.clone(),
            spaces: display
                .spaces
                .iter()
                .map(|space| SpaceSnapshot {
                    uuid: space.uuid.clone(),
                    kind: SpaceKind::from_type(space.kind),
                    // A window on several Spaces is assigned to all desktops; it follows the
                    // person around and needs no restoring.
                    windows: windows
                        .iter()
                        .filter(|w| w.spaces == [space.id])
                        .map(|w| WindowSnapshot {
                            bundle_id: w.bundle_id.clone(),
                            app_name: w.app_name.clone(),
                            title: w.title.clone(),
                            frame: w.frame,
                            minimized: w.minimized,
                            window_id: w.window_id,
                            finder_path: finder_paths
                                .iter()
                                .find(|(id, _)| *id == w.window_id)
                                .map(|(_, p)| p.clone()),
                        })
                        .collect(),
                })
                .collect(),
        })
        .collect();

    let saved_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let snapshot = Snapshot {
        version: SNAPSHOT_VERSION,
        saved_at,
        boot_time: boot::boot_time(),
        displays,
    };
    // Every display has at least one desktop, so none means the window server did not answer.
    if snapshot.desktop_count() == 0 {
        return Err(SpatireError::LayoutUnreadable {
            detail: "the window server listed no desktops".into(),
        });
    }
    Ok(Capture { snapshot, warnings })
}
