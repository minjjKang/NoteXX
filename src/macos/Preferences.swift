import AppKit
import Combine

struct EditorStyle: Equatable {
    var name = "Menlo"
    var size = 15
    var wrap = true

    var font: NSFont {
        NSFont(name: name, size: CGFloat(size))
            ?? .monospacedSystemFont(ofSize: CGFloat(size), weight: .regular)
    }
}

final class Preferences: NSObject, ObservableObject {
    unowned let app: App
    private let defaults: UserDefaults
    private var fontTargetPro = false

    init(app: App, defaults: UserDefaults = .standard) {
        self.app = app
        self.defaults = defaults
    }

    var appearance: String {
        get { defaults.string(forKey: "appearance") ?? "system" }
        set {
            objectWillChange.send()
            defaults.set(newValue, forKey: "appearance")
            applyAppearance()
        }
    }

    func applyAppearance() {
        switch appearance {
        case "light": NSApp.appearance = NSAppearance(named: .aqua)
        case "dark": NSApp.appearance = NSAppearance(named: .darkAqua)
        default: NSApp.appearance = nil
        }
    }

    var dateFormat: String {
        get { defaults.string(forKey: "dateFormat") ?? "" }
        set {
            objectWillChange.send()
            defaults.set(newValue, forKey: "dateFormat")
        }
    }

    var separate: Bool { defaults.bool(forKey: "separateEditors") }

    func setSeparate(_ enabled: Bool, usingPro: Bool) {
        guard enabled != separate else { return }
        let selected = style(pro: usingPro)
        defaults.set(enabled, forKey: "separateEditors")
        edit(pro: enabled) { $0 = selected }
        syncFontPanel(pro: usingPro)
    }

    // Keep the original keys for shared preferences and Light.
    private func prefix(_ pro: Bool) -> String { pro && separate ? "pro." : "" }

    func style(pro: Bool) -> EditorStyle {
        let key = prefix(pro)
        let size = defaults.integer(forKey: key + "fontSize")
        return EditorStyle(
            name: defaults.string(forKey: key + "fontName") ?? "Menlo",
            size: (8...72).contains(size) ? size : 15,
            wrap: !defaults.bool(forKey: key + "noWrap"))
    }

    func edit(pro: Bool, _ change: (inout EditorStyle) -> Void) {
        var value = style(pro: pro)
        change(&value)
        value.size = min(72, max(8, value.size))
        objectWillChange.send()
        let key = prefix(pro)
        defaults.set(value.name, forKey: key + "fontName")
        defaults.set(value.size, forKey: key + "fontSize")
        defaults.set(!value.wrap, forKey: key + "noWrap")
        for editor in app.editors where !separate || editor.pro == pro {
            editor.applyPreferences()
        }
    }

    func syncFontPanel(pro: Bool) {
        let manager = NSFontManager.shared
        guard manager.target === self, manager.fontPanel(false)?.isVisible == true else { return }
        fontTargetPro = pro
        manager.setSelectedFont(style(pro: pro).font, isMultiple: false)
    }

    func chooseFont(pro: Bool) {
        fontTargetPro = pro
        let manager = NSFontManager.shared
        manager.target = self
        manager.setSelectedFont(style(pro: pro).font, isMultiple: false)
        manager.orderFrontFontPanel(nil)
    }

    @objc func changeFont(_ sender: NSFontManager) {
        edit(pro: fontTargetPro) {
            let font = sender.convert($0.font)
            $0.name = font.fontName
            $0.size = Int(font.pointSize)
        }
    }
}
