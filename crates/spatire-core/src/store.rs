//! Presets: named layouts, each in its own file under `presets/`, listed by `presets.json`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::error::SpatireError;
use crate::model::{SNAPSHOT_VERSION, Snapshot};

const INDEX_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetEntry {
    pub id: u64,
    pub name: String,
    /// Seconds since the Unix epoch; `None` when a migrated layout could not be read.
    pub saved_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Index {
    version: u32,
    /// Ids are never reused, so a deleted preset's file can never be mistaken for a new one.
    next_id: u64,
    presets: Vec<PresetEntry>,
}

/// Where Spatire keeps its presets.
pub struct Store {
    dir: PathBuf,
}

/// Saves, renames and deletes read and rewrite the index; the app runs them from separate tasks.
static INDEX: Mutex<()> = Mutex::new(());

/// The lock guards a file, not memory, so a panic in an earlier call leaves nothing inconsistent.
fn index_lock() -> MutexGuard<'static, ()> {
    INDEX.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        Store { dir }
    }

    pub fn default_location() -> Self {
        let home = std::env::var_os("HOME").expect("HOME is set for every macOS login session");
        Store::new(PathBuf::from(home).join("Library/Application Support/Spatire"))
    }

    fn index_path(&self) -> PathBuf {
        self.dir.join("presets.json")
    }

    fn preset_path(&self, id: u64) -> PathBuf {
        self.dir.join(format!("presets/{id}.json"))
    }

    /// The single layout earlier versions kept.
    fn legacy_path(&self) -> PathBuf {
        self.dir.join("layout.json")
    }

    fn read_index(&self) -> Result<Index, SpatireError> {
        let path = self.index_path();
        let unreadable = |detail: String| SpatireError::UnreadableSnapshot {
            path: path.display().to_string(),
            detail,
        };
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Index {
                    version: INDEX_VERSION,
                    next_id: 1,
                    presets: Vec::new(),
                });
            }
            Err(e) => return Err(unreadable(e.to_string())),
        };
        let index: Index = serde_json::from_slice(&bytes).map_err(|e| unreadable(e.to_string()))?;
        if index.version != INDEX_VERSION {
            return Err(unreadable(format!(
                "format version {} is not {INDEX_VERSION}",
                index.version
            )));
        }
        Ok(index)
    }

    fn write_index(&self, index: &Index) -> Result<(), SpatireError> {
        let json = serde_json::to_vec_pretty(index).expect("an index always serializes");
        write_atomically(&self.index_path(), &json)
    }

    /// Turns the layout of earlier versions into a preset called `name`. Does nothing once the
    /// presets exist or when there is no earlier layout.
    pub fn migrate_legacy(&self, name: &str) -> Result<(), SpatireError> {
        let _lock = index_lock();
        if self.index_path().exists() {
            return Ok(());
        }
        let legacy = self.legacy_path();
        let bytes = match std::fs::read(&legacy) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => {
                return Err(SpatireError::UnreadableSnapshot {
                    path: legacy.display().to_string(),
                    detail: e.to_string(),
                });
            }
        };
        // An unreadable layout is moved as it is: restoring it then says why it cannot be read,
        // where dropping it here would lose it without a word.
        let saved_at = parse(&bytes, &legacy).ok().map(|s| s.saved_at);
        write_atomically(&self.preset_path(1), &bytes)?;
        self.write_index(&Index {
            version: INDEX_VERSION,
            next_id: 2,
            presets: vec![PresetEntry {
                id: 1,
                name: name.to_owned(),
                saved_at,
            }],
        })?;
        // Removed only once the preset is listed, so a crash in between loses nothing.
        std::fs::remove_file(&legacy).map_err(|e| SpatireError::Write {
            path: legacy.display().to_string(),
            detail: e.to_string(),
        })
    }

    pub fn list(&self) -> Result<Vec<PresetEntry>, SpatireError> {
        let _lock = index_lock();
        Ok(self.read_index()?.presets)
    }

    pub fn entry(&self, id: u64) -> Result<PresetEntry, SpatireError> {
        self.list()?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or(SpatireError::PresetNotFound { id })
    }

    /// Checks a name for a new preset (or a rename of `renaming`) without writing anything.
    pub fn check_name(&self, name: &str, renaming: Option<u64>) -> Result<String, SpatireError> {
        let _lock = index_lock();
        valid_name(&self.read_index()?, name, renaming)
    }

    pub fn load(&self, id: u64) -> Result<Snapshot, SpatireError> {
        self.entry(id)?;
        let path = self.preset_path(id);
        let bytes = std::fs::read(&path).map_err(|e| SpatireError::UnreadableSnapshot {
            path: path.display().to_string(),
            detail: e.to_string(),
        })?;
        parse(&bytes, &path)
    }

    pub fn save_new(&self, name: &str, snapshot: &Snapshot) -> Result<PresetEntry, SpatireError> {
        let _lock = index_lock();
        let mut index = self.read_index()?;
        let name = valid_name(&index, name, None)?;
        let id = index.next_id;
        write_snapshot(&self.preset_path(id), snapshot)?;
        let entry = PresetEntry {
            id,
            name,
            saved_at: Some(snapshot.saved_at),
        };
        index.next_id += 1;
        index.presets.push(entry.clone());
        self.write_index(&index)?;
        Ok(entry)
    }

    pub fn overwrite(&self, id: u64, snapshot: &Snapshot) -> Result<PresetEntry, SpatireError> {
        let _lock = index_lock();
        let mut index = self.read_index()?;
        let entry = index
            .presets
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or(SpatireError::PresetNotFound { id })?;
        write_snapshot(&self.preset_path(id), snapshot)?;
        entry.saved_at = Some(snapshot.saved_at);
        let entry = entry.clone();
        self.write_index(&index)?;
        Ok(entry)
    }

    pub fn rename(&self, id: u64, name: &str) -> Result<(), SpatireError> {
        let _lock = index_lock();
        let mut index = self.read_index()?;
        let name = valid_name(&index, name, Some(id))?;
        index
            .presets
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or(SpatireError::PresetNotFound { id })?
            .name = name;
        self.write_index(&index)
    }

    pub fn delete(&self, id: u64) -> Result<(), SpatireError> {
        let _lock = index_lock();
        let mut index = self.read_index()?;
        let before = index.presets.len();
        index.presets.retain(|p| p.id != id);
        if index.presets.len() == before {
            return Err(SpatireError::PresetNotFound { id });
        }
        // Unlisted first: a file left behind by a failed removal is never shown again.
        self.write_index(&index)?;
        let path = self.preset_path(id);
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(SpatireError::Write {
                path: path.display().to_string(),
                detail: e.to_string(),
            }),
        }
    }
}

/// The trimmed name, unless it is empty or another preset already has it.
fn valid_name(index: &Index, name: &str, renaming: Option<u64>) -> Result<String, SpatireError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(SpatireError::PresetNameEmpty);
    }
    if index
        .presets
        .iter()
        .any(|p| Some(p.id) != renaming && p.name == name)
    {
        return Err(SpatireError::PresetNameTaken {
            name: name.to_owned(),
        });
    }
    Ok(name.to_owned())
}

fn parse(bytes: &[u8], path: &Path) -> Result<Snapshot, SpatireError> {
    let unreadable = |detail: String| SpatireError::UnreadableSnapshot {
        path: path.display().to_string(),
        detail,
    };
    let snapshot: Snapshot =
        serde_json::from_slice(bytes).map_err(|e| unreadable(e.to_string()))?;
    if snapshot.version != SNAPSHOT_VERSION {
        return Err(unreadable(format!(
            "format version {} is not {SNAPSHOT_VERSION}",
            snapshot.version
        )));
    }
    Ok(snapshot)
}

fn write_snapshot(path: &Path, snapshot: &Snapshot) -> Result<(), SpatireError> {
    let json = serde_json::to_vec_pretty(snapshot).expect("a snapshot always serializes");
    write_atomically(path, &json)
}

/// Writes through a temporary file and a rename so a crash never leaves a half-written file.
fn write_atomically(path: &Path, bytes: &[u8]) -> Result<(), SpatireError> {
    let write_error = |e: std::io::Error| SpatireError::Write {
        path: path.display().to_string(),
        detail: e.to_string(),
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(write_error)?;
    }
    // Per process, so another copy saving at once cannot rename our half-written file.
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    // Flushed before the rename, so a crash cannot leave the new name on unwritten data.
    let written = (|| {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if written.is_err() {
        // Best effort: the write error below is what the person needs to see.
        let _ = std::fs::remove_file(&tmp);
    }
    written.map_err(write_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DisplaySnapshot, SpaceKind, SpaceSnapshot};

    fn snapshot(saved_at: i64) -> Snapshot {
        Snapshot {
            version: SNAPSHOT_VERSION,
            saved_at,
            boot_time: Some(0),
            displays: vec![DisplaySnapshot {
                uuid: "d".into(),
                spaces: vec![SpaceSnapshot {
                    uuid: "s".into(),
                    kind: SpaceKind::Desktop,
                    windows: vec![],
                }],
            }],
        }
    }

    struct TempStore(Store);

    impl TempStore {
        fn new(label: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("spatire-store-{label}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            TempStore(Store::new(dir))
        }
    }

    impl Drop for TempStore {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0.dir);
        }
    }

    #[test]
    fn presets_save_load_rename_and_delete() {
        let store = TempStore::new("crud");
        let store = &store.0;
        assert!(store.list().unwrap().is_empty());

        let work = store.save_new("  Work ", &snapshot(1)).unwrap();
        let home = store.save_new("Home", &snapshot(2)).unwrap();
        assert_eq!(work.name, "Work");
        assert_eq!(store.load(home.id).unwrap(), snapshot(2));

        store.overwrite(work.id, &snapshot(3)).unwrap();
        assert_eq!(store.load(work.id).unwrap(), snapshot(3));
        assert_eq!(store.entry(work.id).unwrap().saved_at, Some(3));

        store.rename(work.id, "Office").unwrap();
        store.delete(home.id).unwrap();
        let names: Vec<_> = store.list().unwrap().into_iter().map(|p| p.name).collect();
        assert_eq!(names, ["Office"]);
        assert!(matches!(
            store.load(home.id),
            Err(SpatireError::PresetNotFound { .. })
        ));

        // A deleted preset's id is not handed out again.
        let next = store.save_new("Home", &snapshot(4)).unwrap();
        assert!(next.id > home.id);
    }

    #[test]
    fn names_must_be_unique_and_not_blank() {
        let store = TempStore::new("names");
        let store = &store.0;
        let a = store.save_new("A", &snapshot(1)).unwrap();
        let b = store.save_new("B", &snapshot(1)).unwrap();
        assert!(matches!(
            store.save_new(" A", &snapshot(1)),
            Err(SpatireError::PresetNameTaken { .. })
        ));
        assert!(matches!(
            store.save_new("  ", &snapshot(1)),
            Err(SpatireError::PresetNameEmpty)
        ));
        assert!(matches!(
            store.rename(b.id, "A"),
            Err(SpatireError::PresetNameTaken { .. })
        ));
        store.rename(a.id, "A").unwrap();
    }

    #[test]
    fn an_earlier_single_layout_becomes_a_preset_once() {
        let store = TempStore::new("migrate");
        let store = &store.0;
        write_snapshot(&store.legacy_path(), &snapshot(7)).unwrap();

        store.migrate_legacy("Default").unwrap();
        let presets = store.list().unwrap();
        assert_eq!(presets.len(), 1);
        assert_eq!(presets[0].name, "Default");
        assert_eq!(presets[0].saved_at, Some(7));
        assert_eq!(store.load(presets[0].id).unwrap(), snapshot(7));
        assert!(!store.legacy_path().exists());

        // Later runs leave the presets alone, even if an old copy writes layout.json again.
        write_snapshot(&store.legacy_path(), &snapshot(8)).unwrap();
        store.migrate_legacy("Default").unwrap();
        assert_eq!(store.list().unwrap(), presets);
    }

    #[test]
    fn nothing_to_migrate_creates_no_presets() {
        let store = TempStore::new("empty");
        let store = &store.0;
        store.migrate_legacy("Default").unwrap();
        assert!(store.list().unwrap().is_empty());
        assert!(!store.index_path().exists());
    }
}
