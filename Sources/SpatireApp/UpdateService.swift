import AppKit
import Observation
import Sparkle

/// A thin wrapper around Sparkle. Enabled only in builds whose Info.plist has SUFeedURL and
/// SUPublicEDKey (scripts/package.sh), so a local build never replaces itself with a release.
@MainActor
@Observable
final class UpdateService {
    let isAvailable: Bool
    private(set) var automaticallyChecks: Bool

    @ObservationIgnored private let gate = RelaunchGate()
    @ObservationIgnored private let controller: SPUStandardUpdaterController?

    init() {
        let info = Bundle.main.infoDictionary ?? [:]
        isAvailable = info["SUFeedURL"] != nil && info["SUPublicEDKey"] != nil
        controller =
            isAvailable
            ? SPUStandardUpdaterController(startingUpdater: true, updaterDelegate: gate, userDriverDelegate: nil)
            : nil
        automaticallyChecks = controller?.updater.automaticallyChecksForUpdates ?? false
    }

    var checksAutomatically: Bool {
        get { automaticallyChecks }
        set {
            controller?.updater.automaticallyChecksForUpdates = newValue
            automaticallyChecks = newValue
        }
    }

    /// Asked before an update quits Spatire to install itself.
    var isBusy: () -> Bool {
        get { gate.isBusy }
        set { gate.isBusy = newValue }
    }

    /// Lets an update held back by `isBusy` go ahead.
    func becameIdle() {
        gate.release()
    }

    func checkForUpdates() {
        // As an accessory app, Sparkle's dialog would otherwise open behind other apps.
        NSApp.activate()
        controller?.checkForUpdates(nil)
    }
}

/// Holds back the quit-and-relaunch of an update while Spatire is saving or restoring: quitting
/// mid-restore would leave a window held by a synthesized drag and hidden apps shown.
@MainActor
private final class RelaunchGate: NSObject, SPUUpdaterDelegate {
    var isBusy: () -> Bool = { false }
    private var pending: (() -> Void)?

    func updater(
        _ updater: SPUUpdater, shouldPostponeRelaunchForUpdate item: SUAppcastItem,
        untilInvokingBlock installHandler: @escaping () -> Void
    ) -> Bool {
        guard isBusy() else { return false }
        pending = installHandler
        return true
    }

    func release() {
        guard let pending else { return }
        self.pending = nil
        pending()
    }
}
