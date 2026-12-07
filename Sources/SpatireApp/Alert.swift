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

    /// Shows the alert with `actionTitle` as the default button, `laterTitle` as the other and a
    /// "Don't show again" checkbox.
    static func offer(title: String, message: String, actionTitle: String, laterTitle: String)
        -> (accepted: Bool, suppress: Bool)
    {
        let alert = make(title: title, message: message, buttons: [actionTitle, laterTitle])
        alert.showsSuppressionButton = true
        NSApp.activate()
        let accepted = alert.runModal() == .alertFirstButtonReturn
        return (accepted, alert.suppressionButton?.state == .on)
    }

    /// Asks for a line of text; returns nil when cancelled.
    static func prompt(title: String, message: String, text: String, actionTitle: String)
        -> String?
    {
        let alert = make(
            title: title, message: message, buttons: [actionTitle, String(localized: "Cancel")])
        let field = NSTextField(string: text)
        field.frame = NSRect(x: 0, y: 0, width: 260, height: 24)
        alert.accessoryView = field
        alert.window.initialFirstResponder = field
        NSApp.activate()
        guard alert.runModal() == .alertFirstButtonReturn else { return nil }
        return field.stringValue
    }

    private static func make(title: String, message: String, buttons: [String]) -> NSAlert {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = message
        for button in buttons {
            alert.addButton(withTitle: button)
        }
        return alert
    }

    private static func run(title: String, message: String, buttons: [String]) -> NSApplication.ModalResponse {
        let alert = make(title: title, message: message, buttons: buttons)
        // A menu bar app is never active on its own; without this the alert opens behind other apps.
        NSApp.activate()
        return alert.runModal()
    }
}
