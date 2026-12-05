import SwiftUI

struct MenuContent: View {
    @Bindable var model: AppModel
    @Environment(\.openSettings) private var openSettings

    var body: some View {
        if !model.isTrusted {
            Button("Allow Accessibility Access…", action: model.requestAccess)
            Divider()
        }

        Button(action: model.save) {
            if model.activity == .saving {
                Text("Saving…")
            } else {
                Text("Save Current Layout")
            }
        }
        .disabled(model.activity != .idle)

        Button(action: model.restore) {
            if model.activity == .restoring {
                Text("Restoring…")
            } else {
                Text("Restore Saved Layout")
            }
        }
        .disabled(model.activity != .idle || !hasSavedLayout)

        savedLayoutLabel

        Divider()

        Toggle("Launch at Login", isOn: $model.launchAtLogin)

        Divider()

        Button("Settings…") {
            NSApp.activate()
            openSettings()
        }
        .keyboardShortcut(",")

        Button("Quit Spatire") {
            NSApp.terminate(nil)
        }
        .keyboardShortcut("q")
        // Quitting mid-restore would leave a window held by a synthesized drag.
        .disabled(model.activity != .idle)
    }

    private var hasSavedLayout: Bool {
        if case .saved = model.savedLayout { true } else { false }
    }

    @ViewBuilder private var savedLayoutLabel: some View {
        switch model.savedLayout {
        case .unknown:
            EmptyView()
        case .none:
            Text("Not saved yet")
        case .saved(let date):
            Text("Last saved: \(date.formatted(date: .abbreviated, time: .shortened))")
        case .unreadable:
            Text("Saved layout cannot be read")
        }
    }
}
