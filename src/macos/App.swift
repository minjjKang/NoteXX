import AppKit

@_cdecl("notexx_run")
public func run() {
    let app = NSApplication.shared
    #if DEBUG
        if App.testing {
            // Do not enter the activation / launch path, even for the legacy flag.
            app.setActivationPolicy(.accessory)
            let tests = App()
            _ = tests.makeMenu()
            tests.testWindows()
            return
        }
    #endif
    app.setActivationPolicy(.regular)
    let delegate = App()
    app.delegate = delegate
    app.mainMenu = delegate.makeMenu()
    withExtendedLifetime(delegate) { app.run() }
}

func showError(_ error: Error) {
    #if DEBUG
        if App.testing {
            FileHandle.standardError.write(Data((error.localizedDescription + "\n").utf8))
            exit(EXIT_FAILURE)
        }
    #endif
    let alert = NSAlert()
    alert.messageText = "작업을 완료할 수 없습니다"
    alert.informativeText = error.localizedDescription
    alert.runModal()
}

final class App: NSObject, NSApplicationDelegate {
    #if DEBUG
        static let testing =
            CommandLine.arguments.dropFirst().first.map { ["--headless-test", "--ui-test"].contains($0) }
            ?? false
    #else
        static let testing = false
    #endif
    #if SPARKLE
        let updates = Updates()
    #endif
    // Unbundled Cargo builds keep the single-process editor for development.
    let edition: Edition?
    var isPro: Bool { edition == .pro || (edition == nil && active?.pro == true) }

    init(edition: Edition? = Bundle.main.bundleIdentifier.flatMap(Edition.init(rawValue:))) {
        self.edition = edition
        super.init()
    }

    lazy var session = LightSession(folder: dataFolder)
    var pendingFiles: [URL] = []
    var launched = false
    var quitting = false
    var proMenuItems: [NSMenuItem] = []
    var editors: [EditorWindow] = []
    var active: EditorWindow? { NSApp.mainWindow?.windowController as? EditorWindow }
    var dataFolder = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        .appendingPathComponent("NoteXX", isDirectory: true)

    func applicationDidFinishLaunching(_ notification: Notification) {
        var pro = edition == .pro
        var options = true
        var files = pendingFiles
        pendingFiles.removeAll()
        for arg in CommandLine.arguments.dropFirst() {
            if options && arg == "--" {
                options = false
            } else if options && arg == "--pro" {
                pro = true
            } else if options && arg == "--light" {
                pro = false
            } else if !options || !arg.hasPrefix("-") {
                files.append(URL(fileURLWithPath: arg))
            }
        }
        if let edition, pro != (edition == .pro) {
            edition.other.launch(files: files) { NSApp.terminate(nil) }
            return
        }
        #if SPARKLE
            updates.start()
        #endif
        launched = true
        openEdition(pro: pro, files: files)
        NSApp.activate(ignoringOtherApps: true)
    }

    func openEdition(pro: Bool, files: [URL]) {
        if pro {
            openPro()?.importFiles(files)
            return
        }
        restoreLight()
        openFiles(files)
        if editors.isEmpty {
            let empty = light()
            if FileManager.default.fileExists(atPath: session.legacyFile.path) {
                empty.status.stringValue = "파일 메뉴에서 이전 Light 세션 가져오기"
            }
        }
    }

    func application(_ sender: NSApplication, open urls: [URL]) {
        let files = urls.filter { $0.isFileURL }
        if launched { openEdition(pro: isPro, files: files) } else { pendingFiles.append(contentsOf: files) }
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if !flag && editors.isEmpty { openEdition(pro: isPro, files: []) }
        return true
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        for editor in editors where editor.pro && !editor.canClose() { return .terminateCancel }
        if editors.contains(where: { !$0.pro }) && !checkpoint() {
            for editor in editors where !editor.pro && !editor.canClose() { return .terminateCancel }
        }
        quitting = true
        return .terminateNow
    }

    @discardableResult
    func light(tabIn parent: EditorWindow? = nil) -> EditorWindow {
        if !session.restoring && !editors.contains(where: { !$0.pro }) {
            restoreLight()
            if let restored = editors.last(where: { !$0.pro }) { return restored }
        }
        let editor = EditorWindow(app: self, pro: false)
        editors.append(editor)
        if !App.testing, let other = parent?.window, let window = editor.window, parent?.pro == false {
            other.addTabbedWindow(window, ordered: .above)
        } else if let prior = active?.window {
            editor.window?.cascadeTopLeft(from: NSPoint(x: prior.frame.minX + 22, y: prior.frame.maxY - 22))
        }
        editor.showWindow(nil)
        return editor
    }

    @discardableResult
    func openPro() -> EditorWindow? {
        if let editor = editors.first(where: { $0.pro }) {
            editor.showWindow(nil)
            return editor
        }
        let editor = EditorWindow(app: self, pro: true)
        do {
            try editor.load("library", ["path": dataFolder.path])
            editors.append(editor)
            editor.showWindow(nil)
            return editor
        } catch {
            showError(error)
            return nil
        }
    }

    func openFiles(_ urls: [URL]) {
        if !urls.isEmpty && !editors.contains(where: { !$0.pro }) { restoreLight() }
        for url in urls {
            let path = url.resolvingSymlinksInPath().path
            if let editor = editors.first(where: { !$0.pro && $0.path == path }) {
                editor.showWindow(nil)
                continue
            }
            let parent = active?.pro == false ? active : editors.last(where: { !$0.pro })
            let reuse = parent?.isBlank == true
            let editor = reuse ? parent! : light(tabIn: parent)
            do {
                try editor.load("load", ["path": path])
                editor.showWindow(nil)
            } catch {
                if !reuse { editor.close() }
                showError(error)
            }
        }
    }

    @objc func newDocument(_ sender: Any?) {
        if isPro { openPro()?.change("newNote") } else { light() }
    }

    @objc func newTab(_ sender: Any?) { light(tabIn: active) }

    @objc func switchMode(_ sender: Any?) {
        if let edition {
            edition.other.launch()
        } else if active?.pro == true {
            if let editor = editors.last(where: { !$0.pro }) { editor.showWindow(nil) } else { light() }
        } else {
            openPro()
        }
    }

    @objc func openDocument(_ sender: Any?) {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        let pro = isPro
        if pro { panel.prompt = "가져오기" }
        guard panel.runModal() == .OK else { return }
        openEdition(pro: pro, files: panel.urls)
    }

    @objc func help(_ sender: Any?) {
        if let url = Bundle.main.url(forResource: "macos", withExtension: "md") {
            if let text = try? String(contentsOf: url, encoding: .utf8) {
                let alert = NSAlert()
                alert.messageText = "NoteXX 사용법"
                let scroll = NSScrollView(frame: NSRect(x: 0, y: 0, width: 520, height: 360))
                scroll.hasVerticalScroller = true
                let view = NSTextView(frame: scroll.bounds)
                view.autoresizingMask = [.width]
                view.textContainer?.widthTracksTextView = true
                view.isEditable = false
                view.textContainerInset = NSSize(width: 10, height: 8)
                view.font = .systemFont(ofSize: 14)
                view.string = text.replacingOccurrences(of: "**", with: "")
                    .replacingOccurrences(of: "## ", with: "").replacingOccurrences(of: "# ", with: "")
                    .replacingOccurrences(of: "`", with: "")
                scroll.documentView = view
                alert.accessoryView = scroll
                alert.runModal()
            }
        }
    }
}
