/// `detail` fields carry the system's own words, shown untranslated next to the app's message.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum SpatireError {
    #[error("Spatire needs the Accessibility permission to read and move windows")]
    AccessibilityDenied,
    #[error("no layout has been saved yet")]
    NothingSaved,
    #[error("saved layout {path} cannot be read: {detail}")]
    UnreadableSnapshot { path: String, detail: String },
    #[error("cannot write {path}: {detail}")]
    Write { path: String, detail: String },
    #[error("{detail}")]
    MissionControlStuck { detail: String },
    #[error("{detail}")]
    AddDesktopsFailed { detail: String },
    #[error("display {display} has no display id to find it in Mission Control")]
    DisplayNotFound { display: u32 },
    #[error("{detail}")]
    DockSettings { detail: String },
}
