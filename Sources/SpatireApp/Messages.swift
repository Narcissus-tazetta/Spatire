import Foundation
import SpatireCore

// Numbers are interpolated as strings so every key uses %@ and translations can reorder them.

/// `detail` is the system's own wording; it stays untranslated so a bug report can quote it.
func withDetail(_ message: String, _ detail: String) -> String {
    String(
        localized: "\(message) (\(detail))",
        comment: "A message followed by the system's own description of the failure.")
}

private func number(_ value: UInt32) -> String {
    String(value)
}

extension WindowLabel {
    var text: String {
        guard let title else { return app }
        return String(localized: "\(app) “\(title)”", comment: "An app name and one of its window titles.")
    }
}

extension Reason {
    var text: String {
        switch self {
        case .desktopGone:
            String(localized: "the desktop no longer exists")
        case .targetDesktopGone:
            String(localized: "the target desktop no longer exists")
        case .noShortcut(let desktop):
            String(localized: "desktop \(number(desktop)) has no keyboard shortcut (only 1–16 do)")
        case .desktopDidNotAppear(let desktop):
            String(localized: "desktop \(number(desktop)) did not come on screen")
        case .onNoDesktop:
            String(localized: "the window is on no desktop")
        case .notAccessible(let detail):
            withDetail(String(localized: "the app does not expose the window to accessibility"), detail)
        case .couldNotRaise(let detail):
            withDetail(String(localized: "could not bring the window to the front"), detail)
        case .noFrame:
            String(localized: "the window reports no frame")
        case .noGrabSpot:
            String(localized: "no free spot in the title bar to hold")
        case .didNotFollowDrag:
            String(localized: "the window did not follow the drag")
        case .couldNotChangeMinimizing(let detail):
            withDetail(String(localized: "could not minimize or unminimize the window"), detail)
        case .didNotMinimize:
            String(localized: "the window did not minimize")
        case .didNotUnminimize:
            String(localized: "the window did not come back from the Dock")
        case .endedAt(let x, let y, let width, let height):
            String(
                localized:
                    "ended at \(String(format: "%.0f", x)),\(String(format: "%.0f", y)) \(String(format: "%.0f", width))×\(String(format: "%.0f", height))",
                comment: "Where a window ended up: x,y then width×height.")
        case .newWindowDidNotAppear:
            String(localized: "the new window did not show up")
        case .fullScreenNoShortcut:
            String(localized: "it was a full-screen app, which has no shortcut to switch to")
        case .noThumbnail:
            String(localized: "Mission Control showed no thumbnail for the window")
        case .didNotLand:
            String(localized: "the window stayed put after being dropped on the desktop")
        case .turnedFullScreenUndone:
            String(localized: "the drop made the window full screen; it was taken out of full screen again")
        case .leftInFullScreen:
            String(localized: "the drop made the window full screen and it could not be taken out again")
        case .appStayedHidden:
            String(localized: "the app is hidden and did not show its windows when asked to")
        case .other(let detail):
            withDetail(String(localized: "an unexpected error occurred"), detail)
        }
    }
}

extension Problem {
    var text: String {
        switch self {
        case .displayNotConnected(let display):
            String(localized: "Display \(number(display)) is not connected.")
        case .fullScreen(let window):
            String(localized: "\(window.text) was in full screen and was left as is.")
        case .nowFullScreen(let window):
            String(localized: "\(window.text) is in full screen now and was left as is.")
        case .notLaunched(let app, .notInstalled):
            String(localized: "\(app) was not launched because it is not installed.")
        case .notLaunched(let app, .didNotStart):
            String(localized: "\(app) did not start in time.")
        case .notLaunched(let app, .failed(let detail)):
            withDetail(String(localized: "\(app) could not be launched."), detail)
        case .launchTimedOut(let seconds):
            String(
                localized:
                    "Launched apps were still opening windows after \(number(seconds)) seconds; later windows were not restored."
            )
        case .slowApp(let app):
            String(localized: "\(app) answered too slowly; some of its windows may not have been found.")
        case .finderUnavailable(let detail):
            withDetail(
                String(
                    localized:
                        "Finder could not tell which folders its windows show, so Finder windows were matched by title only and closed ones were not reopened."
                ),
                detail)
        case .notOpen(let window):
            String(localized: "\(window.text) is not open.")
        case .folderGone(let window, let path):
            String(localized: "\(window.text) was not reopened because \(path) no longer exists.")
        case .couldNotReopen(let window, let reason):
            String(localized: "Could not reopen \(window.text): \(reason.text)")
        case .couldNotMove(let window, let reason):
            String(localized: "Could not move \(window.text): \(reason.text)")
        case .couldNotPlace(let window, let reason):
            String(localized: "Could not place \(window.text): \(reason.text)")
        case .couldNotReturn(let reason):
            String(localized: "Could not go back to the desktop you started on: \(reason.text)")
        case .stillShown(let app):
            String(localized: "\(app) was hidden before the restore and could not be hidden again.")
        case .movedBySwitching(let window, let detail):
            withDetail(
                String(
                    localized:
                        "\(window.text) could not be moved without switching desktops, so the screen switched to carry it."
                ),
                detail)
        case .desktopsAddedInMissionControl(let detail):
            withDetail(
                String(
                    localized:
                        "Desktops could not be added without opening Mission Control, so Mission Control added them."
                ),
                detail)
        case .desktopsNotReordered(let display, let detail):
            withDetail(
                String(
                    localized:
                        "The desktops of display \(number(display)) could not be put in their saved order, so they were left in their current order."
                ),
                detail)
        }
    }
}

extension SaveWarning {
    var text: String {
        switch self {
        case .slowApp(let app):
            String(localized: "\(app) answered too slowly; some of its windows may have been saved without a title.")
        case .finderFoldersNotSaved(let detail):
            withDetail(String(localized: "The folders of Finder windows were not saved."), detail)
        }
    }
}
