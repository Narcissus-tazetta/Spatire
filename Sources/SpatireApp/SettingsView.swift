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
