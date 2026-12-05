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

    @ObservationIgnored private let controller: SPUStandardUpdaterController?

    init() {
        let info = Bundle.main.infoDictionary ?? [:]
        isAvailable = info["SUFeedURL"] != nil && info["SUPublicEDKey"] != nil
        controller =
            isAvailable
            ? SPUStandardUpdaterController(startingUpdater: true, updaterDelegate: nil, userDriverDelegate: nil)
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

    func checkForUpdates() {
        // As an accessory app, Sparkle's dialog would otherwise open behind other apps.
        NSApp.activate()
        controller?.checkForUpdates(nil)
    }
}
