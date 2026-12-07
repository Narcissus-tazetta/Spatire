import SpatireCore
import SwiftUI

struct MenuContent: View {
    @Bindable var model: AppModel
    @Environment(\.openSettings) private var openSettings

    var body: some View {
        if !model.isTrusted {
            Button("Allow Accessibility Access…", action: model.requestAccess)
            Divider()
        }

        Menu {
            ForEach(model.presetList, id: \.id) { preset in
                Button(preset.name) { model.save(to: preset.id) }
            }
            if !model.presetList.isEmpty {
                Divider()
            }
            Button("New Preset…", action: model.saveAsNewPreset)
        } label: {
            if model.activity == .saving {
                Text("Saving…")
            } else {
                Text("Save Current Layout To")
            }
        }
        .disabled(model.activity != .idle)

        Menu {
            ForEach(model.presetList, id: \.id) { preset in
                Button {
                    model.restore(preset.id)
                } label: {
                    Text(preset.name)
                    if let savedAt = preset.savedAt {
                        Text(
                            Date(timeIntervalSince1970: TimeInterval(savedAt)).formatted(
                                date: .abbreviated, time: .shortened))
                    }
                }
            }
        } label: {
            switch model.activity {
            case .waitingToRestore: Text("Waiting to Restore…")
            case .restoring: Text("Restoring…")
            default: Text("Restore Preset")
            }
        }
        .disabled(model.activity != .idle || model.presetList.isEmpty)

        presetsLabel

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

    @ViewBuilder private var presetsLabel: some View {
        switch model.presets {
        case .unknown:
            EmptyView()
        case .loaded(let list) where list.isEmpty:
            Text("Not saved yet")
        case .loaded:
            EmptyView()
        case .unreadable:
            Text("Presets cannot be read")
        }
    }
}
