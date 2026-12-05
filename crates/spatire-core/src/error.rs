#[derive(Debug, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum SpatireError {
    #[error("Spatire needs the Accessibility permission to read and move windows")]
    AccessibilityDenied,
    #[error("no layout has been saved yet")]
    NothingSaved,
    #[error("saved layout {path} cannot be read: {reason}")]
    UnreadableSnapshot { path: String, reason: String },
    #[error("cannot write {path}: {reason}")]
    Write { path: String, reason: String },
    #[error("{0}")]
    System(String),
}
