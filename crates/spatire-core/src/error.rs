/// `detail` fields carry the system's own words, shown untranslated next to the app's message.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum SpatireError {
    #[error("Spatire needs the Accessibility permission to read and move windows")]
    AccessibilityDenied,
    /// A macOS update removed private functions Spatire reads the desktops with.
    #[error("this version of macOS lacks functions Spatire needs: {names}")]
    SystemFunctionsMissing { names: String },
    #[error("preset {id} no longer exists")]
    PresetNotFound { id: u64 },
    #[error("a preset needs a name")]
    PresetNameEmpty,
    #[error("a preset named {name} already exists")]
    PresetNameTaken { name: String },
    #[error("saved layout {path} cannot be read: {detail}")]
    UnreadableSnapshot { path: String, detail: String },
    #[error("cannot write {path}: {detail}")]
    Write { path: String, detail: String },
    /// The window server did not list the desktops or windows; acting on an empty answer would
    /// overwrite the saved layout with nothing or report every window as closed.
    #[error("the current desktops and windows cannot be read: {detail}")]
    LayoutUnreadable { detail: String },
    #[error("{detail}")]
    MissionControlStuck { detail: String },
    #[error("{detail}")]
    AddDesktopsFailed { detail: String },
    #[error("display {display} has no display id to find it in Mission Control")]
    DisplayNotFound { display: u32 },
    #[error("{detail}")]
    DockSettings { detail: String },
}
