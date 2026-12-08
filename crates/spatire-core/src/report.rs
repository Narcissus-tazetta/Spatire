//! What a save or restore tells the person, as data. The app words it in the person's language;
//! `Display` is the English the CLI prints. `detail` fields carry the system's own words, which are
//! shown untranslated so a bug report can quote them.

use std::fmt;

use crate::model::WindowSnapshot;

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct WindowLabel {
    pub app: String,
    /// None when the window has no title.
    pub title: Option<String>,
}

impl WindowLabel {
    pub fn of(w: &WindowSnapshot) -> Self {
        Self {
            app: w.app_name.clone(),
            title: w.title.clone().filter(|t| !t.is_empty()),
        }
    }
}

impl fmt::Display for WindowLabel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.title {
            Some(t) => write!(f, "{} “{}”", self.app, t),
            None => f.write_str(&self.app),
        }
    }
}

/// Why a window could not be moved, placed or reopened.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum Reason {
    DesktopGone,
    TargetDesktopGone,
    /// Desktop switching goes through the keyboard shortcuts, which macOS has for 1–16 only.
    NoShortcut {
        desktop: u32,
    },
    DesktopDidNotAppear {
        desktop: u32,
    },
    OnNoDesktop,
    /// `detail` says where the window was looked for, to tell apart why it was missing.
    NotAccessible {
        detail: String,
    },
    CouldNotRaise {
        detail: String,
    },
    NoFrame,
    NoGrabSpot,
    DidNotFollowDrag,
    CouldNotChangeMinimizing {
        detail: String,
    },
    DidNotMinimize,
    DidNotUnminimize,
    EndedAt {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    },
    NewWindowDidNotAppear,
    FullScreenNoShortcut,
    /// Mission Control showed no thumbnail for the window.
    NoThumbnail,
    /// The thumbnail was dropped on the desktop but the window stayed where it was.
    DidNotLand,
    /// The drop made the window full screen; it was taken out of full screen again.
    TurnedFullScreenUndone,
    /// The drop made the window full screen and it could not be taken out again.
    LeftInFullScreen,
    /// The app is hidden and did not show its windows when asked to.
    AppStayedHidden,
    Other {
        detail: String,
    },
}

impl From<String> for Reason {
    fn from(detail: String) -> Self {
        Self::Other { detail }
    }
}

impl From<&str> for Reason {
    fn from(detail: &str) -> Self {
        Self::Other {
            detail: detail.to_owned(),
        }
    }
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DesktopGone => f.write_str("the desktop no longer exists"),
            Self::TargetDesktopGone => f.write_str("the target desktop no longer exists"),
            Self::NoShortcut { desktop } => {
                write!(
                    f,
                    "desktop {desktop} has no keyboard shortcut (only 1–16 do)"
                )
            }
            Self::DesktopDidNotAppear { desktop } => {
                write!(f, "desktop {desktop} did not come on screen")
            }
            Self::OnNoDesktop => f.write_str("the window is on no desktop"),
            Self::NotAccessible { detail } => write!(
                f,
                "the app does not expose the window to accessibility ({detail})"
            ),
            Self::CouldNotRaise { detail } => {
                write!(f, "could not bring the window to the front ({detail})")
            }
            Self::NoFrame => f.write_str("the window reports no frame"),
            Self::NoGrabSpot => f.write_str("no free spot in the title bar to hold"),
            Self::DidNotFollowDrag => f.write_str("the window did not follow the drag"),
            Self::CouldNotChangeMinimizing { detail } => {
                write!(f, "could not change minimizing ({detail})")
            }
            Self::DidNotMinimize => f.write_str("the window did not minimize"),
            Self::DidNotUnminimize => f.write_str("the window did not come back from the Dock"),
            Self::EndedAt {
                x,
                y,
                width,
                height,
            } => write!(f, "ended at {x:.0},{y:.0} {width:.0}×{height:.0}"),
            Self::NewWindowDidNotAppear => f.write_str("the new window did not show up"),
            Self::FullScreenNoShortcut => {
                f.write_str("it was a full-screen app, which has no shortcut to switch to")
            }
            Self::NoThumbnail => f.write_str("Mission Control showed no thumbnail for the window"),
            Self::DidNotLand => {
                f.write_str("the window stayed put after being dropped on the desktop")
            }
            Self::TurnedFullScreenUndone => f.write_str(
                "the drop made the window full screen; it was taken out of full screen again",
            ),
            Self::LeftInFullScreen => f.write_str(
                "the drop made the window full screen and it could not be taken out again",
            ),
            Self::AppStayedHidden => {
                f.write_str("the app is hidden and did not show its windows when asked to")
            }
            Self::Other { detail } => f.write_str(detail),
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum LaunchFailure {
    NotInstalled,
    DidNotStart,
    /// `detail` is NSWorkspace's localized description when it gave one.
    Failed {
        detail: String,
    },
}

impl fmt::Display for LaunchFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotInstalled => f.write_str("it is not installed"),
            Self::DidNotStart => f.write_str("it did not start in time"),
            Self::Failed { detail } => f.write_str(detail),
        }
    }
}

/// Something a restore could not do.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum Problem {
    DisplayNotConnected {
        display: u32,
    },
    FullScreen {
        window: WindowLabel,
    },
    /// Saved on a desktop but in full screen now: someone put it there since the save.
    NowFullScreen {
        window: WindowLabel,
    },
    NotLaunched {
        app: String,
        reason: LaunchFailure,
    },
    LaunchTimedOut {
        seconds: u32,
    },
    SlowApp {
        app: String,
    },
    FinderUnavailable {
        detail: String,
    },
    NotOpen {
        window: WindowLabel,
    },
    FolderGone {
        window: WindowLabel,
        path: String,
    },
    CouldNotReopen {
        window: WindowLabel,
        reason: Reason,
    },
    CouldNotMove {
        window: WindowLabel,
        reason: Reason,
    },
    CouldNotPlace {
        window: WindowLabel,
        reason: Reason,
    },
    CouldNotReturn {
        reason: Reason,
    },
    StillShown {
        app: String,
    },
    /// The window was carried the fallback way, which switches desktops on screen; `detail` says
    /// why the move without switching did not work.
    MovedBySwitching {
        window: WindowLabel,
        detail: String,
    },
    /// Desktops were added through Mission Control, which opens on screen; `detail` says why
    /// adding them without it did not work.
    DesktopsAddedInMissionControl {
        detail: String,
    },
    /// The desktops stay in the order they were in; windows are still carried to their own.
    DesktopsNotReordered {
        display: u32,
        detail: String,
    },
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DisplayNotConnected { display } => {
                write!(f, "display {display} is not connected")
            }
            Self::FullScreen { window } => write!(f, "{window} was in full screen; left as is"),
            Self::NowFullScreen { window } => {
                write!(f, "{window} is in full screen now; left as is")
            }
            Self::NotLaunched { app, reason } => write!(f, "{app} was not launched: {reason}"),
            Self::LaunchTimedOut { seconds } => write!(
                f,
                "launched apps were still opening windows after {seconds} s; later windows were not restored"
            ),
            Self::SlowApp { app } => write!(
                f,
                "{app} answered too slowly; some of its windows may not be found"
            ),
            Self::FinderUnavailable { detail } => write!(
                f,
                "could not ask Finder which folders its windows show ({detail}); Finder windows were matched by title only and closed ones were not reopened"
            ),
            Self::NotOpen { window } => write!(f, "{window} is not open"),
            Self::FolderGone { window, path } => {
                write!(f, "{window} was not reopened: {path} no longer exists")
            }
            Self::CouldNotReopen { window, reason } => {
                write!(f, "could not reopen {window}: {reason}")
            }
            Self::CouldNotMove { window, reason } => write!(f, "could not move {window}: {reason}"),
            Self::CouldNotPlace { window, reason } => {
                write!(f, "could not place {window}: {reason}")
            }
            Self::CouldNotReturn { reason } => {
                write!(f, "could not go back to the starting screen: {reason}")
            }
            Self::StillShown { app } => {
                write!(f, "{app} was hidden before and could not be hidden again")
            }
            Self::MovedBySwitching { window, detail } => write!(
                f,
                "{window} could not be moved without switching desktops ({detail}); it was carried by switching instead"
            ),
            Self::DesktopsAddedInMissionControl { detail } => write!(
                f,
                "desktops could not be added without opening Mission Control ({detail}); Mission Control added them instead"
            ),
            Self::DesktopsNotReordered { display, detail } => write!(
                f,
                "the desktops of display {display} could not be put in their saved order ({detail}); they keep their current order"
            ),
        }
    }
}

/// Something a save left out.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum SaveWarning {
    SlowApp { app: String },
    FinderFoldersNotSaved { detail: String },
}

impl fmt::Display for SaveWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SlowApp { app } => write!(
                f,
                "{app} answered too slowly; some of its windows may be saved without a title"
            ),
            Self::FinderFoldersNotSaved { detail } => {
                write!(f, "Finder folders were not saved: {detail}")
            }
        }
    }
}
