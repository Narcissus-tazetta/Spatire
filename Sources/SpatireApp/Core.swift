import SpatireCore

/// The Rust core blocks while it reads and drives the screen, so every call leaves the main actor.
enum Core {
    @concurrent static func save(to target: SaveTarget) async throws -> SaveSummary {
        try saveCurrentLayout(target: target)
    }

    @concurrent static func migrate(name: String) async throws {
        try migrateSavedLayout(name: name)
    }

    @concurrent static func presets() async throws -> [PresetInfo] {
        try listPresets()
    }

    @concurrent static func rename(_ id: UInt64, to name: String) async throws {
        try renamePreset(id: id, name: name)
    }

    @concurrent static func delete(_ id: UInt64) async throws {
        try deletePreset(id: id)
    }

    @concurrent static func turnOffDesktopReordering() async throws {
        try SpatireCore.turnOffDesktopReordering()
    }

    @concurrent static func waitForWindowsToSettle() async -> Bool {
        // The quiet period is meant to outlast the gap between one app macOS reopens at login and
        // the next (a guess, not measured); the cap keeps a window that keeps changing from
        // postponing the restore forever.
        SpatireCore.waitForWindowsToSettle(quietSeconds: 5, timeoutSeconds: 60)
    }

    @concurrent static func restore(_ id: UInt64, reopenFinderWindows: Bool, launchApps: Bool)
        async throws -> RestoreReport
    {
        try restorePreset(
            id: id, dryRun: false, reopenFinderWindows: reopenFinderWindows, launchApps: launchApps)
    }
}
