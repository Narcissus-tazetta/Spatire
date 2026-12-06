import SpatireCore

/// The Rust core blocks while it reads and drives the screen, so every call leaves the main actor.
enum Core {
    @concurrent static func save() async throws -> SaveSummary {
        try saveCurrentLayout()
    }

    @concurrent static func savedInfo() async throws -> SaveSummary? {
        try savedLayoutInfo()
    }

    @concurrent static func turnOffDesktopReordering() async throws {
        try SpatireCore.turnOffDesktopReordering()
    }

    @concurrent static func restore(reopenFinderWindows: Bool, launchApps: Bool) async throws
        -> RestoreReport
    {
        try restoreSavedLayout(
            dryRun: false, reopenFinderWindows: reopenFinderWindows, launchApps: launchApps)
    }
}
