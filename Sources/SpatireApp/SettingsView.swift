import SpatireCore
import SwiftUI

struct SettingsView: View {
    @Bindable var model: AppModel
    @Bindable var updates: UpdateService

    var body: some View {
        Form {
            Section("Permissions") {
                LabeledContent("Accessibility") {
                    if model.isTrusted {
                        Text("Allowed")
                    } else {
                        Button("Allow…", action: model.requestAccess)
                    }
                }
            }

            Section("General") {
                Toggle("Launch at Login", isOn: $model.launchAtLogin)
                Toggle("Reopen Closed Finder Windows", isOn: $model.reopensFinderWindows)
                Toggle("Launch Closed Apps", isOn: $model.launchesClosedApps)
            }

            Section("Presets") {
                if model.presetList.isEmpty {
                    Text("No presets yet. Choose Save Current Layout To > New Preset… in the menu.")
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(model.presetList, id: \.id) { preset in
                        PresetRow(preset: preset, model: model)
                    }
                }
            }

            Section {
                Picker("Restore After Restart", selection: $model.autoRestorePresetID) {
                    Text("Off").tag(UInt64?.none)
                    ForEach(model.presetList, id: \.id) { preset in
                        Text(preset.name).tag(UInt64?.some(preset.id))
                    }
                }
                .disabled(model.presetList.isEmpty)
            } footer: {
                VStack(alignment: .leading, spacing: 4) {
                    Text(
                        "Restores the preset once, the first time Spatire opens after the Mac starts, when the windows macOS reopens have settled."
                    )
                    if model.autoRestorePresetID != nil && !model.launchAtLogin {
                        Text("Launch at Login is off, so Spatire will not be open to do this.")
                            .foregroundStyle(.orange)
                    }
                }
                .font(.footnote)
                .foregroundStyle(.secondary)
            }

            Section("Updates") {
                if updates.isAvailable {
                    Toggle("Check for Updates Automatically", isOn: $updates.checksAutomatically)
                    Button("Check for Updates…", action: updates.checkForUpdates)
                } else {
                    Text("Updates are turned off in local builds.")
                        .foregroundStyle(.secondary)
                }
            }

            Section {
                LabeledContent("Version", value: version)
            }
        }
        .formStyle(.grouped)
        .onAppear(perform: model.refreshLaunchAtLogin)
        .frame(width: 420)
        .fixedSize(horizontal: false, vertical: true)
    }

    private var version: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "—"
    }
}

private struct PresetRow: View {
    let preset: PresetInfo
    let model: AppModel
    @State private var name: String
    @FocusState private var editing: Bool

    init(preset: PresetInfo, model: AppModel) {
        self.preset = preset
        self.model = model
        _name = State(initialValue: preset.name)
    }

    var body: some View {
        HStack {
            TextField("Name", text: $name)
                .labelsHidden()
                .focused($editing)
                .onSubmit(commit)
            if let savedAt = preset.savedAt {
                Text(
                    Date(timeIntervalSince1970: TimeInterval(savedAt)).formatted(
                        date: .abbreviated, time: .shortened)
                )
                .foregroundStyle(.secondary)
            }
            Button(role: .destructive) {
                model.delete(preset)
            } label: {
                Image(systemName: "trash")
            }
            .buttonStyle(.borderless)
            .help("Delete")
            .accessibilityLabel(Text("Delete \(preset.name)"))
        }
        .onChange(of: editing) {
            if !editing { commit() }
        }
        .onChange(of: preset.name) {
            name = preset.name
        }
    }

    private func commit() {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed != preset.name else {
            name = preset.name
            return
        }
        Task {
            if !(await model.rename(preset.id, to: name)) {
                name = preset.name
            }
        }
    }
}
