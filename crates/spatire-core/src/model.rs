use serde::{Deserialize, Serialize};

/// Bumped whenever a stored field changes meaning; older files are rejected rather than misread.
pub const SNAPSHOT_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    /// Sum of the distances between origins and sizes; 0 for identical frames.
    pub fn distance(&self, other: &Rect) -> f64 {
        (self.x - other.x).abs()
            + (self.y - other.y).abs()
            + (self.width - other.width).abs()
            + (self.height - other.height).abs()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub version: u32,
    /// Seconds since the Unix epoch.
    pub saved_at: i64,
    /// When the Mac started, in seconds since the Unix epoch. Window ids are only meaningful
    /// within one boot: they start over and get reused after a restart.
    #[serde(default)]
    pub boot_time: Option<i64>,
    pub displays: Vec<DisplaySnapshot>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisplaySnapshot {
    /// The window server's display identifier (a UUID string).
    pub uuid: String,
    /// Every Space of the display in Mission Control order, empty desktops included.
    pub spaces: Vec<SpaceSnapshot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpaceKind {
    Desktop,
    Fullscreen,
    Other,
}

impl SpaceKind {
    pub fn from_type(kind: i64) -> Self {
        match kind {
            0 => Self::Desktop,
            4 => Self::Fullscreen,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpaceSnapshot {
    /// Survives restarts, unlike the numeric Space id.
    pub uuid: String,
    pub kind: SpaceKind,
    /// Front-to-back order.
    pub windows: Vec<WindowSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowSnapshot {
    pub bundle_id: String,
    pub app_name: String,
    pub title: Option<String>,
    pub frame: Rect,
    pub minimized: bool,
    /// CGWindowID at save time. Matches the same window only until the app quits.
    pub window_id: u32,
    /// Folder shown by a Finder window.
    pub finder_path: Option<String>,
}

impl Snapshot {
    pub fn window_count(&self) -> usize {
        self.displays
            .iter()
            .flat_map(|d| &d.spaces)
            .map(|s| s.windows.len())
            .sum()
    }

    pub fn desktop_count(&self) -> usize {
        self.displays
            .iter()
            .flat_map(|d| &d.spaces)
            .filter(|s| s.kind == SpaceKind::Desktop)
            .count()
    }
}
