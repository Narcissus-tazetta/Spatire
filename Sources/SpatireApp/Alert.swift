import AppKit

@MainActor
enum Alert {
    static func show(title: String, message: String) {
        _ = run(title: title, message: message, buttons: [])
    }

    static func show(title: String, items: [String]) {
        show(title: title, message: items.map { "• \($0)" }.joined(separator: "\n"))
    }

    /// Shows the alert with `actionTitle` as the default button and a Cancel button; returns
    /// whether the action was chosen.
    static func ask(title: String, message: String, actionTitle: String) -> Bool {
        run(title: title, message: message, buttons: [actionTitle, String(localized: "Cancel")])
            == .alertFirstButtonReturn
    }

    private static func run(title: String, message: String, buttons: [String]) -> NSApplication.ModalResponse {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = message
        for button in buttons {
            alert.addButton(withTitle: button)
        }
        // A menu bar app is never active on its own; without this the alert opens behind other apps.
        NSApp.activate()
        return alert.runModal()
    }
}
