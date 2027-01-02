import AppKit

extension Core {
    func dateText(_ pattern: String, now: Date = Date()) throws -> String {
        if pattern.isEmpty {
            let time = now.formatted(date: .omitted, time: .shortened)
            let date = now.formatted(date: .numeric, time: .omitted)
            return "\(time) \(date)"
        }
        let calendar = Calendar(identifier: .gregorian)
        let parts = [Calendar.Component.year, .month, .day, .hour, .minute, .second]
            .map { calendar.component($0, from: now) }
        struct Formatted: Decodable { let text: String }
        let result: Formatted = try call("formatDate", ["parts": parts], text: pattern)
        return result.text
    }
}

final class DateFormatSettings: NSObject, NSTextFieldDelegate {
    static var pattern: String {
        get { UserDefaults.standard.string(forKey: "dateFormat") ?? "" }
        set { UserDefaults.standard.set(newValue, forKey: "dateFormat") }
    }

    private let core = Core()
    private let alert = NSAlert()
    private let field = NSTextField(frame: NSRect(x: 0, y: 49, width: 340, height: 26))
    private let preview = NSTextField(wrappingLabelWithString: "")
    private var value: String { field.stringValue.trimmingCharacters(in: .whitespacesAndNewlines) }

    func show() {
        alert.messageText = "시간/날짜 형식 (F5)"
        alert.informativeText = "예시  YYYYMMDD  ·  YYYY-MM-DD HH:mm:ss\n비워 두면 시스템 기본값을 사용합니다."
        alert.addButton(withTitle: "저장")
        alert.addButton(withTitle: "취소").keyEquivalent = "\u{1b}"
        let panel = NSView(frame: NSRect(x: 0, y: 0, width: 340, height: 76))
        field.stringValue = Self.pattern
        field.placeholderString = "시스템 기본값"
        field.delegate = self
        preview.frame = NSRect(x: 0, y: 0, width: 340, height: 42)
        panel.addSubview(field)
        panel.addSubview(preview)
        alert.accessoryView = panel
        alert.window.initialFirstResponder = field
        updatePreview()
        if alert.runModal() == .alertFirstButtonReturn && alert.buttons[0].isEnabled {
            Self.pattern = value
        }
    }

    func controlTextDidChange(_ notification: Notification) { updatePreview() }

    private func updatePreview() {
        do {
            preview.stringValue = "미리 보기  " + (try core.dateText(value))
            preview.textColor = .secondaryLabelColor
            alert.buttons[0].isEnabled = true
        } catch {
            preview.stringValue = error.localizedDescription
            preview.textColor = .systemRed
            alert.buttons[0].isEnabled = false
        }
    }
}

extension App {
    @objc func showSettings(_ sender: Any?) { DateFormatSettings().show() }
}
