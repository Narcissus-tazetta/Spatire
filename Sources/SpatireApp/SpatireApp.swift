import SwiftUI

@main
struct SpatireApp: App {
    @State private var model = AppModel()
    @State private var updates = UpdateService()

    var body: some Scene {
        MenuBarExtra {
            MenuContent(model: model)
        } label: {
            // The symbol's own description ("group of three rectangles") would otherwise be what
            // VoiceOver reads for the menu bar item.
            Image(systemName: "rectangle.3.group")
                .accessibilityLabel("Spatire")
        }
        .menuBarExtraStyle(.menu)

        Settings {
            SettingsView(model: model, updates: updates)
        }
    }
}
