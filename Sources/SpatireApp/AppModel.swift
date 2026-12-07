import AppKit
import Observation
import SpatireCore

@MainActor
@Observable
final class AppModel {
    enum Activity: Equatable {
        case idle, saving, waitingToRestore, restoring, changingDockSettings
    }

    enum Presets: Equatable {
        case unknown
        case loaded([PresetInfo])
        case unreadable
    }

    private(set) var activity = Activity.idle {
        didSet {
            if activity == .idle && oldValue != .idle {
                onIdle?()
            }
        }
    }
    /// Called each time a save, restore or Dock change has finished.
    @ObservationIgnored var onIdle: (() -> Void)?
    private(set) var presets = Presets.unknown
    private(set) var isTrusted: Bool
    private(set) var launchesAtLogin: Bool
    var reopensFinderWindows: Bool {
        didSet { UserDefaults.standard.set(reopensFinderWindows, forKey: Self.reopenFinderWindowsKey) }
    }
    var launchesClosedApps: Bool {
        didSet { UserDefaults.standard.set(launchesClosedApps, forKey: Self.launchClosedAppsKey) }
    }
    /// The preset restored once after the Mac starts; nil turns that off.
    var autoRestorePresetID: UInt64? {
        didSet {
            if let autoRestorePresetID {
                UserDefaults.standard.set(Int(autoRestorePresetID), forKey: Self.autoRestorePresetKey)
            } else {
                UserDefaults.standard.removeObject(forKey: Self.autoRestorePresetKey)
            }
        }
    }

    @ObservationIgnored private var trustWatch: Task<Void, Never>?
    @ObservationIgnored private var approvalWatch: Task<Void, Never>?

    private static let reopenFinderWindowsKey = "reopenFinderWindows"
    private static let launchClosedAppsKey = "launchClosedApps"
    private static let skipReorderingNoticeKey = "skipReorderingNotice"
    private static let autoRestorePresetKey = "autoRestorePresetID"
    private static let lastLaunchBootTimeKey = "lastLaunchBootTime"
    private static let accessibilitySettings = URL(
        string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")!

    init() {
        isTrusted = accessibilityTrusted()
        launchesAtLogin = LoginItem.isEnabled
        reopensFinderWindows =
            UserDefaults.standard.object(forKey: Self.reopenFinderWindowsKey) as? Bool ?? true
        launchesClosedApps =
            UserDefaults.standard.object(forKey: Self.launchClosedAppsKey) as? Bool ?? true
        autoRestorePresetID =
            (UserDefaults.standard.object(forKey: Self.autoRestorePresetKey) as? Int).map(UInt64.init)
        let firstLaunchSinceBoot = Self.recordLaunch()
        if !isTrusted {
            watchTrust()
        }
        Task { await startUp(firstLaunchSinceBoot: firstLaunchSinceBoot) }
    }

    var presetList: [PresetInfo] {
        if case .loaded(let list) = presets { list } else { [] }
    }

    var launchAtLogin: Bool {
        get { launchesAtLogin }
        set { setLaunchAtLogin(newValue) }
    }

    func requestAccess() {
        _ = requestAccessibility()
        watchTrust()
    }

    func save(to id: UInt64) {
        run(save: .preset(id: id))
    }

    func saveAsNewPreset() {
        guard activity == .idle else { return }
        var name = defaultPresetName()
        while true {
            guard
                let entered = Alert.prompt(
                    title: String(localized: "Save as a New Preset"),
                    message: String(localized: "Name the preset for the current layout."),
                    text: name, actionTitle: String(localized: "Save"))
            else { return }
            name = entered.trimmingCharacters(in: .whitespacesAndNewlines)
            if let problem = nameProblem(name, renaming: nil) {
                Alert.show(title: problem, message: "")
                continue
            }
            break
        }
        run(save: .newPreset(name: name))
    }

    private func run(save target: SaveTarget) {
        guard activity == .idle else { return }
        activity = .saving
        Task {
            let result: Result<SaveSummary, any Error>
            do {
                result = .success(try await Core.save(to: target))
            } catch {
                result = .failure(error)
            }
            // Alerts are modal; the menu must not stay disabled behind one.
            activity = .idle
            await reloadPresets()
            switch result {
            case .success(let summary):
                if !summary.warnings.isEmpty {
                    Alert.show(
                        title: String(localized: "The layout was saved, with some gaps"),
                        items: summary.warnings.map(\.text))
                }
                if summary.desktopsReorderAutomatically
                    && !UserDefaults.standard.bool(forKey: Self.skipReorderingNoticeKey)
                {
                    offerToStopReordering()
                }
            case .failure(let error):
                present(error)
            }
        }
    }

    func restore(_ id: UInt64) {
        guard activity == .idle else { return }
        activity = .restoring
        Task { await runRestore(id) }
    }

    private func runRestore(_ id: UInt64) async {
        activity = .restoring
        let reopenFinderWindows = reopensFinderWindows
        let launchApps = launchesClosedApps
        let result: Result<RestoreReport, any Error>
        do {
            result = .success(
                try await Core.restore(
                    id, reopenFinderWindows: reopenFinderWindows, launchApps: launchApps))
        } catch {
            result = .failure(error)
        }
        activity = .idle
        switch result {
        case .success(let report):
            if !report.problems.isEmpty {
                Alert.show(
                    title: String(localized: "Some windows could not be restored"),
                    items: report.problems.map(\.text))
            }
        case .failure(let error):
            present(error)
        }
    }

    /// Returns whether the preset now has the name.
    func rename(_ id: UInt64, to name: String) async -> Bool {
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        if let problem = nameProblem(name, renaming: id) {
            Alert.show(title: problem, message: "")
            return false
        }
        do {
            try await Core.rename(id, to: name)
        } catch {
            present(error)
            await reloadPresets()
            return false
        }
        await reloadPresets()
        return true
    }

    func delete(_ preset: PresetInfo) {
        let confirmed = Alert.ask(
            title: String(localized: "Delete “\(preset.name)”?"),
            message: String(localized: "The saved layout is deleted. This cannot be undone."),
            actionTitle: String(localized: "Delete"))
        guard confirmed else { return }
        Task {
            do {
                try await Core.delete(preset.id)
            } catch {
                present(error)
            }
            if autoRestorePresetID == preset.id {
                autoRestorePresetID = nil
            }
            await reloadPresets()
        }
    }

    /// Why a preset cannot take the name, or nil when it can. The core checks again; this only
    /// lets the person fix the name before the screen is read.
    private func nameProblem(_ name: String, renaming: UInt64?) -> String? {
        if name.isEmpty {
            return String(localized: "Enter a name for the preset.")
        }
        if presetList.contains(where: { $0.name == name && $0.id != renaming }) {
            return String(localized: "A preset named “\(name)” already exists.")
        }
        return nil
    }

    private func defaultPresetName() -> String {
        let names = Set(presetList.map(\.name))
        var number = presetList.count + 1
        while names.contains(String(localized: "Layout \(String(number))")) {
            number += 1
        }
        return String(localized: "Layout \(String(number))")
    }

    /// Records this launch's boot and returns whether it is Spatire's first launch since the Mac
    /// started. Recorded even when automatic restore is off, so turning it on later does not make
    /// the next relaunch of Spatire (an update, say) look like a restart.
    private static func recordLaunch() -> Bool {
        guard let boot = bootTime() else { return false }
        let defaults = UserDefaults.standard
        let previous = defaults.object(forKey: lastLaunchBootTimeKey) as? Int
        defaults.set(Int(boot), forKey: lastLaunchBootTimeKey)
        return previous != Int(boot)
    }

    private func startUp(firstLaunchSinceBoot: Bool) async {
        do {
            try await Core.migrate(name: String(localized: "Default"))
        } catch {
            present(error)
        }
        let loadError = await reloadPresets()
        if firstLaunchSinceBoot {
            restoreAfterStartup(loadError: loadError)
        }
    }

    /// Every way this can decline to restore says so: a restore that silently did not happen
    /// looks like one that failed to move anything.
    private func restoreAfterStartup(loadError: (any Error)?) {
        guard let id = autoRestorePresetID else { return }
        let title = String(localized: "The layout was not restored after the restart")
        if let loadError {
            Alert.show(
                title: title,
                message: withDetail(String(localized: "The presets cannot be read."), "\(loadError)"))
            return
        }
        guard presetList.contains(where: { $0.id == id }) else {
            autoRestorePresetID = nil
            Alert.show(
                title: title,
                message: String(
                    localized: "The preset chosen in Settings no longer exists. Choose another one there."))
            return
        }
        guard isTrusted else {
            let open = Alert.ask(
                title: title,
                message: String(
                    localized:
                        "Spatire needs Accessibility access. Turn on Spatire in the list that Open System Settings shows."
                ),
                actionTitle: String(localized: "Open System Settings"))
            if open {
                NSWorkspace.shared.open(Self.accessibilitySettings)
            }
            return
        }
        guard activity == .idle else { return }
        activity = .waitingToRestore
        Task {
            // macOS is still reopening the apps and windows of the last session; windows that
            // show up after the restore would stay where macOS put them.
            _ = await Core.waitForWindowsToSettle()
            await runRestore(id)
        }
    }

    /// Spatire cannot put desktops back in order, so a setting that keeps shuffling them undoes
    /// part of every save.
    private func offerToStopReordering() {
        let choice = Alert.offer(
            title: String(localized: "macOS rearranges your desktops"),
            message: String(
                localized:
                    "“Automatically rearrange Spaces based on most recent use” is on, so the order of your desktops changes as you use them, and Spatire cannot put it back. Windows still return to their own desktops.\n\nTurn it off? The Dock restarts; your desktops and windows stay as they are."
            ),
            actionTitle: String(localized: "Turn Off"),
            laterTitle: String(localized: "Not Now"))
        if choice.suppress {
            UserDefaults.standard.set(true, forKey: Self.skipReorderingNoticeKey)
        }
        guard choice.accepted, activity == .idle else { return }
        activity = .changingDockSettings
        Task {
            let result: Result<Void, any Error>
            do {
                result = .success(try await Core.turnOffDesktopReordering())
            } catch {
                result = .failure(error)
            }
            activity = .idle
            if case .failure(let error) = result {
                present(error)
            }
        }
    }

    /// Returns the error when the presets cannot be read.
    @discardableResult
    private func reloadPresets() async -> (any Error)? {
        do {
            presets = .loaded(try await Core.presets())
            return nil
        } catch {
            presets = .unreadable
            return error
        }
    }

    private func setLaunchAtLogin(_ enabled: Bool) {
        do {
            try LoginItem.set(enabled)
        } catch {
            Alert.show(
                title: String(localized: "Launch at login could not be changed"),
                message: error.localizedDescription)
        }
        refreshLaunchAtLogin()
        if LoginItem.awaitsApproval {
            watchLoginItemApproval()
        }
    }

    /// Login items can be changed in System Settings while Spatire runs.
    func refreshLaunchAtLogin() {
        launchesAtLogin = LoginItem.isEnabled
    }

    /// The approval happens in System Settings, which sends no notification; check until the
    /// item is no longer waiting for it.
    private func watchLoginItemApproval() {
        guard approvalWatch == nil else { return }
        approvalWatch = Task {
            while !Task.isCancelled && LoginItem.awaitsApproval {
                try? await Task.sleep(for: .seconds(1.5))
            }
            refreshLaunchAtLogin()
            approvalWatch = nil
        }
    }

    /// Accessibility is granted in System Settings while Spatire keeps running; there is no
    /// notification for it, so check until it arrives.
    private func watchTrust() {
        guard trustWatch == nil else { return }
        trustWatch = Task {
            while !Task.isCancelled {
                if accessibilityTrusted() {
                    isTrusted = true
                    break
                }
                try? await Task.sleep(for: .seconds(1.5))
            }
            trustWatch = nil
        }
    }

    private func present(_ error: any Error) {
        guard let error = error as? SpatireError else {
            Alert.show(title: String(localized: "Something went wrong"), message: "\(error)")
            return
        }
        switch error {
        case .AccessibilityDenied:
            isTrusted = false
            watchTrust()
            let open = Alert.ask(
                title: String(localized: "Spatire needs Accessibility access"),
                message: String(
                    localized: "Turn on Spatire in the list that Open System Settings shows, then try again."),
                actionTitle: String(localized: "Open System Settings"))
            if open {
                NSWorkspace.shared.open(Self.accessibilitySettings)
            }
        case .SystemFunctionsMissing(let names):
            Alert.show(
                title: String(localized: "Spatire does not work on this version of macOS"),
                message: withDetail(
                    String(localized: "A macOS update removed functions Spatire needs. Check for a newer Spatire."),
                    names))
        case .PresetNotFound:
            Task { await reloadPresets() }
            Alert.show(
                title: String(localized: "The preset no longer exists"),
                message: String(localized: "It may have been deleted while Spatire was working."))
        case .PresetNameEmpty:
            Alert.show(title: String(localized: "Enter a name for the preset."), message: "")
        case .PresetNameTaken(let name):
            Alert.show(title: String(localized: "A preset named “\(name)” already exists."), message: "")
        case .UnreadableSnapshot(let path, let detail):
            Alert.show(
                title: String(localized: "The saved layout cannot be read"),
                message: withDetail(path, detail))
        case .Write(let path, let detail):
            Alert.show(
                title: String(localized: "The layout could not be saved"),
                message: withDetail(path, detail))
        case .LayoutUnreadable(let detail):
            Alert.show(
                title: String(localized: "The current desktops and windows could not be read"),
                message: withDetail(String(localized: "Try again in a moment."), detail))
        case .MissionControlStuck(let detail):
            Alert.show(
                title: String(localized: "Mission Control did not close"),
                message: withDetail(String(localized: "Close Mission Control, then try again."), detail))
        case .AddDesktopsFailed(let detail):
            Alert.show(
                title: String(localized: "Desktops could not be added"),
                message: withDetail(
                    String(localized: "Add the missing desktops in Mission Control, then try again."),
                    detail))
        case .DisplayNotFound(let display):
            Alert.show(
                title: String(localized: "A display could not be found"),
                message: String(localized: "Display \(String(display)) could not be found in Mission Control."))
        case .DockSettings(let detail):
            Alert.show(
                title: String(localized: "The Dock setting could not be changed"),
                message: withDetail(
                    String(localized: "Turn it off in System Settings > Desktop & Dock."), detail))
        }
    }
}
