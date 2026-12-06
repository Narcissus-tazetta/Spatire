use std::io::Write;
use std::path::{Path, PathBuf};

use crate::error::SpatireError;
use crate::model::{SNAPSHOT_VERSION, Snapshot};

pub fn default_path() -> PathBuf {
    let home = std::env::var_os("HOME").expect("HOME is set for every macOS login session");
    PathBuf::from(home).join("Library/Application Support/Spatire/layout.json")
}

/// Writes through a temporary file and a rename so a crash never leaves a half-written layout.
pub fn save(snapshot: &Snapshot, path: &Path) -> Result<(), SpatireError> {
    let write_error = |e: std::io::Error| SpatireError::Write {
        path: path.display().to_string(),
        detail: e.to_string(),
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(write_error)?;
    }
    let json = serde_json::to_vec_pretty(snapshot).expect("a snapshot always serializes");
    // Per process, so another copy saving at once cannot rename our half-written file.
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    // Flushed before the rename, so a crash cannot leave the new name on unwritten data.
    let written = (|| {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(&json)?;
        file.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if written.is_err() {
        // Best effort: the write error below is what the person needs to see.
        let _ = std::fs::remove_file(&tmp);
    }
    written.map_err(write_error)
}

pub fn load(path: &Path) -> Result<Snapshot, SpatireError> {
    let unreadable = |detail: String| SpatireError::UnreadableSnapshot {
        path: path.display().to_string(),
        detail,
    };
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(SpatireError::NothingSaved);
        }
        Err(e) => return Err(unreadable(e.to_string())),
    };
    let snapshot: Snapshot =
        serde_json::from_slice(&bytes).map_err(|e| unreadable(e.to_string()))?;
    if snapshot.version != SNAPSHOT_VERSION {
        return Err(unreadable(format!(
            "format version {} is not {SNAPSHOT_VERSION}",
            snapshot.version
        )));
    }
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DisplaySnapshot, SpaceKind, SpaceSnapshot};

    #[test]
    fn a_saved_layout_loads_back_unchanged() {
        let dir = std::env::temp_dir().join(format!("spatire-store-{}", std::process::id()));
        let path = dir.join("layout.json");
        let snapshot = Snapshot {
            version: SNAPSHOT_VERSION,
            saved_at: 1,
            boot_time: Some(0),
            displays: vec![DisplaySnapshot {
                uuid: "d".into(),
                spaces: vec![SpaceSnapshot {
                    uuid: "s".into(),
                    kind: SpaceKind::Desktop,
                    windows: vec![],
                }],
            }],
        };
        save(&snapshot, &path).unwrap();
        assert_eq!(load(&path).unwrap(), snapshot);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_missing_file_means_nothing_saved() {
        let path = std::env::temp_dir().join("spatire-does-not-exist/layout.json");
        assert!(matches!(load(&path), Err(SpatireError::NothingSaved)));
    }
}
