import AppKit
import Observation
import SpatireCore

@MainActor
@Observable
final class AppModel {
    enum Activity: Equatable {
        case idle, saving, restoring, changingDockSettings
    }

    enum SavedLayout: Equatable {
        case unknown
        case none
        case saved(Date)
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
    private(set) var savedLayout = SavedLayout.unknown
    private(set) var isTrusted: Bool
    private(set) var launchesAtLogin: Bool
    var reopensFinderWindows: Bool {
        didSet { UserDefaults.standard.set(reopensFinderWindows, forKey: Self.reopenFinderWindowsKey) }
    }
    var launchesClosedApps: Bool {
        didSet { UserDefaults.standard.set(launchesClosedApps, forKey: Self.launchClosedAppsKey) }
    }

    @ObservationIgnored private var trustWatch: Task<Void, Never>?
    @ObservationIgnored private var approvalWatch: Task<Void, Never>?

    private static let reopenFinderWindowsKey = "reopenFinderWindows"
    private static let launchClosedAppsKey = "launchClosedApps"
    private static let skipReorderingNoticeKey = "skipReorderingNotice"
    private static let accessibilitySettings = URL(
        string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")!

    init() {
        isTrusted = accessibilityTrusted()
        launchesAtLogin = LoginItem.isEnabled
        reopensFinderWindows =
            UserDefaults.standard.object(forKey: Self.reopenFinderWindowsKey) as? Bool ?? true
        launchesClosedApps =
            UserDefaults.standard.object(forKey: Self.launchClosedAppsKey) as? Bool ?? true
        if !isTrusted {
            watchTrust()
        }
        Task { await loadSavedLayout() }
    }

    var launchAtLogin: Bool {
        get { launchesAtLogin }
        set { setLaunchAtLogin(newValue) }
    }

    func requestAccess() {
        _ = requestAccessibility()
        watchTrust()
    }

    func save() {
        guard activity == .idle else { return }
        activity = .saving
        Task {
            let result: Result<SaveSummary, any Error>
            do {
                result = .success(try await Core.save())
            } catch {
                result = .failure(error)
            }
            // Alerts are modal; the menu must not stay disabled behind one.
            activity = .idle
            switch result {
            case .success(let summary):
                savedLayout = .saved(Date(timeIntervalSince1970: TimeInterval(summary.savedAt)))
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

    func restore() {
        guard activity == .idle else { return }
        activity = .restoring
        let reopenFinderWindows = reopensFinderWindows
        let launchApps = launchesClosedApps
        Task {
            let result: Result<RestoreReport, any Error>
            do {
                result = .success(try await Core.restore(
                        reopenFinderWindows: reopenFinderWindows, launchApps: launchApps))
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
    }

    /// Spatire cannot put desktops back in order, so a setting that keeps shuffling them undoes
    /// part of every save.
    private func offerToStopReordering() {
        let choice = Alert.offer(
            title: String(localized: "macOS rearranges your desktops"),
            message: String(
                localized: "“Automatically rearrange Spaces based on most recent use” is on, so the order of your desktops changes as you use them, and Spatire cannot put it back. Windows still return to their own desktops.\n\nTurn it off? The Dock restarts; your desktops and windows stay as they are."),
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

    private func loadSavedLayout() async {
        let loaded: SavedLayout
        do {
            loaded =
                if let summary = try await Core.savedInfo() {
                    .saved(Date(timeIntervalSince1970: TimeInterval(summary.savedAt)))
                } else {
                    .none
                }
        } catch {
            loaded = .unreadable
        }
        // A save or restore that finished first knows better than this older read.
        if savedLayout == .unknown {
            savedLayout = loaded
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
        case .NothingSaved:
            savedLayout = .none
            Alert.show(
                title: String(localized: "No layout has been saved yet"),
                message: String(localized: "Choose Save Current Layout first."))
        case .UnreadableSnapshot(let path, let detail):
            savedLayout = .unreadable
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
