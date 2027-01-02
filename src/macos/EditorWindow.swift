import AppKit

final class LightWindow: NSWindow {
    static func tabIndex(
        key: String, modifiers: NSEvent.ModifierFlags, current: Int, count: Int
    ) -> Int? {
        guard count > 1 else { return nil }
        let flags = modifiers.intersection([.command, .control, .option, .shift])
        if flags == .command, key.count == 1, let number = Int(key), (1...9).contains(number),
            number <= count
        {
            return number - 1
        }
        guard key == "\t" || key == "\u{19}" else { return nil }
        if flags == .control { return (current + 1) % count }
        if flags == [.control, .shift] { return (current + count - 1) % count }
        return nil
    }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        guard let group = tabGroup, let key = event.charactersIgnoringModifiers,
            let current = group.windows.firstIndex(of: self),
            let index = Self.tabIndex(
                key: key, modifiers: event.modifierFlags, current: current, count: group.windows.count)
        else { return super.performKeyEquivalent(with: event) }
        group.selectedWindow = group.windows[index]
        return true
    }
}

final class EditorWindow: NSWindowController, NSWindowDelegate, NSTextViewDelegate, NSMenuItemValidation {
    unowned let app: App
    let pro: Bool
    let core = Core()
    let source = SourceView()
    let preview = PreviewView()
    let sourceScroll = NSScrollView()
    let previewScroll = NSScrollView()
    let panes = NSStackView()
    let position = NSTextField(labelWithString: "")
    let status = NSTextField(labelWithString: "")
    let encoding = NSPopUpButton()
    let eol = NSPopUpButton()
    var navigation: ProNavigationView?
    let books = LibraryTableView()
    let notes = LibraryTableView()
    let search = NSSearchField()
    let titleField = NSTextField()
    let empty = NSButton(title: "새 노트 만들기", target: nil, action: nil)
    static let views = ["편집", "분할", "미리 보기"]
    static let viewKeys = ["Write", "Split", "Preview"]
    let modes = NSSegmentedControl(labels: views, trackingMode: .selectOne, target: nil, action: nil)
    var catalogue: Catalogue?
    var path: String?
    var loading = false
    var dirty = false {
        didSet {
            updateDraftTabTitle()
            window?.isDocumentEdited = dirty
            status.stringValue = dirty ? "수정됨" : (path == nil ? "" : "저장됨")
        }
    }
    var isBlank: Bool { !pro && path == nil && source.string.isEmpty }
    var autoSave: Timer?
    var renderTimer: Timer?
    var mode = 0
    var wrap: Bool { !UserDefaults.standard.bool(forKey: "noWrap") }

    init(app: App, pro: Bool) {
        self.app = app
        self.pro = pro
        let windowType = pro ? NSWindow.self : LightWindow.self
        let window = windowType.init(
            contentRect: NSRect(x: 0, y: 0, width: pro ? 1140 : 860, height: 680),
            styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
        super.init(window: window)
        window.delegate = self
        window.isReleasedWhenClosed = false
        window.tabbingMode = pro ? .disallowed : .automatic
        window.tabbingIdentifier = pro ? "Pro" : "Light"
        window.title = pro ? "NoteXX Pro" : "NoteXX"
        updateDraftTabTitle()
        window.minSize = NSSize(width: pro ? 800 : 560, height: 420)
        window.center()
        if !App.testing { window.setFrameAutosaveName(pro ? "NoteXX Pro" : "NoteXX Light") }
        buildLayout()
        source.owner = self
        source.delegate = self
        preview.delegate = self
        preview.owner = self
        window.initialFirstResponder = source
        applyPreferences()
        updatePosition()
    }
    required init?(coder: NSCoder) { return nil }

    func load(_ op: String, _ args: [String: Any] = [:], text: String = "") throws {
        let doc: Document = try core.call(op, args, text: text)
        apply(doc, op)
    }

    func apply(_ doc: Document, _ op: String) {
        loading = true
        defer { loading = false }
        autoSave?.invalidate()
        renderTimer?.invalidate()
        path = doc.path
        source.string = doc.text ?? ""
        source.undoManager?.removeAllActions()
        source.setSelectedRange(NSRange(location: 0, length: 0))
        source.scrollToBeginningOfDocument(nil)
        preview.scrollToBeginningOfDocument(nil)
        updateFormat(doc)
        if let data = doc.catalogue {
            if op != "note" { search.stringValue = "" }
            showCatalogue(data)
            titleField.stringValue = data.title ?? ""
            titleField.isEnabled = path != nil
            empty.isHidden = path != nil
            modes.isEnabled = path != nil
        }
        if !pro {
            setFileTitle()
            app.scheduleSession()
        }
        if op == "newNote" && mode == 2 { mode = 1 }
        if let view = doc.view {
            mode = Self.viewKeys.firstIndex(of: view) ?? 1
            navigation?.updateArrangement()
        }
        dirty = false
        updateMode()
        updatePosition()
    }

    private func updateDraftTabTitle() {
        guard !pro, path == nil, let window, let text = source.textStorage?.mutableString else { return }
        var end = 0
        text.getLineStart(nil, end: nil, contentsEnd: &end, for: NSRange(location: 0, length: 0))
        let firstLine = text.substring(to: end).trimmingCharacters(in: .whitespaces)
        let title = firstLine.isEmpty ? "제목 없음" : firstLine
        if window.tab.title != title { window.tab.title = title }
    }

    func setFileTitle() {
        guard let path else { return }
        let url = URL(fileURLWithPath: path)
        window?.representedURL = url
        window?.title = url.lastPathComponent + " — NoteXX Light"
        window?.tab.title = url.lastPathComponent
        if !App.testing { NSDocumentController.shared.noteNewRecentDocumentURL(url) }
    }

    func updateFormat(_ doc: Document) {
        encoding.selectItem(withTitle: doc.encoding)
        if eol.item(withTitle: "혼합") != nil { eol.removeItem(withTitle: "혼합") }
        if doc.eol == "혼합" {
            eol.addItem(withTitle: "혼합")
            eol.lastItem?.isEnabled = false
        }
        eol.selectItem(withTitle: doc.eol)
        let enabled = !pro || path != nil
        encoding.isEnabled = enabled
        eol.isEnabled = enabled
    }

    @objc func changeFormat(_ sender: NSPopUpButton) {
        do {
            let doc: Document = try core.call(
                sender === encoding ? "encoding" : "eol", ["index": sender.indexOfSelectedItem])
            updateFormat(doc)
            modified()
        } catch { showError(error) }
    }

    func textDidChange(_ notification: Notification) {
        guard !loading, notification.object as? NSTextView === source else { return }
        modified()
        scheduleRender()
        updatePosition()
    }

    func modified() {
        dirty = !isBlank
        guard pro else {
            app.scheduleSession()
            return
        }
        autoSave?.invalidate()
        autoSave = Timer.scheduledTimer(withTimeInterval: 0.85, repeats: false) { [weak self] _ in
            guard let self, self.dirty else { return }
            if self.source.hasMarkedText() || NSApp.modalWindow != nil {
                self.modified()
                return
            }
            _ = self.save(automatic: true)
        }
    }

    func textViewDidChangeSelection(_ notification: Notification) {
        if !loading {
            updatePosition()
            if !pro { app.scheduleSession() }
        }
    }

    func updatePosition() {
        guard let text = source.textStorage?.mutableString else { return }
        let cursor = min(source.selectedRange().location, text.length)
        if text.length > 1_048_576 {
            position.stringValue = "위치 \(cursor)   ·   UTF-16 \(text.length)"
            return
        }
        let prefix = text.substring(to: cursor)
        let row = prefix.utf8.reduce(1) { $1 == 10 ? $0 + 1 : $0 }
        let column =
            prefix.suffix(
                from: prefix.lastIndex(of: "\n").map { prefix.index(after: $0) } ?? prefix.startIndex
            ).count + 1
        position.stringValue = "\(row)행  \(column)열    ·    \(source.string.count)자"
    }

    @objc func saveDocument(_ sender: Any?) {
        if pro { _ = commitNote() } else { _ = save() }
    }
    @objc func saveAs(_ sender: Any?) { _ = save(asCopy: true) }

    @discardableResult
    func save(asCopy: Bool = false, automatic: Bool = false) -> Bool {
        if pro && path == nil { return true }
        let export = pro && asCopy
        if !export { autoSave?.invalidate() }
        var target = path
        if asCopy || path == nil {
            if App.testing { return false }
            let panel = NSSavePanel()
            panel.nameFieldStringValue =
                path.map { URL(fileURLWithPath: $0).lastPathComponent } ?? "제목 없음.txt"
            guard panel.runModal() == .OK, let url = panel.url else { return false }
            target = url.resolvingSymlinksInPath().path
        }
        guard let target else { return false }
        do {
            let text = source.string
            func write(overwrite: Bool) throws -> ResultInfo {
                try core.call("save", ["path": target, "overwrite": overwrite, "export": export], text: text)
            }
            var result = try write(overwrite: false)
            if result.conflict == true {
                if App.testing { return false }
                if automatic {
                    status.stringValue = "외부 변경 · ⌘S로 확인"
                    return false
                }
                let alert = NSAlert()
                alert.messageText = "파일이 변경되었거나 이미 존재합니다"
                alert.informativeText = target
                alert.addButton(withTitle: "취소")
                alert.addButton(withTitle: "덮어쓰기").hasDestructiveAction = true
                guard alert.runModal() == .alertSecondButtonReturn else { return false }
                result = try write(overwrite: true)
            }
            if !export {
                path = target
                if let data = result.catalogue { showCatalogue(data) }
                if !pro {
                    setFileTitle()
                    app.scheduleSession()
                }
                dirty = false
            }
            return true
        } catch {
            if automatic { status.stringValue = "저장 실패 · ⌘S로 확인" } else { showError(error) }
            return false
        }
    }

    func rememberLayout() {
        guard pro && catalogue != nil else { return }
        do {
            let _: ResultInfo = try core.call("remember", ["view": Self.viewKeys[mode]])
        } catch { showError(error) }
    }

    @objc func toggleNavigation(_ sender: Any?) {
        guard let navigation else { return }
        core.stackLists(!navigation.sizes.stacked)
        navigation.updateArrangement()
        rememberLayout()
        scheduleRender()
    }

    func canClose() -> Bool {
        if pro {
            guard commitNote() else {
                if App.testing { return false }
                let alert = NSAlert()
                alert.messageText = "노트에 저장하지 않은 변경 사항이 있습니다"
                alert.informativeText = "계속 편집하거나 별도 파일로 내보낸 뒤 닫을 수 있습니다."
                alert.addButton(withTitle: "계속 편집")
                alert.addButton(withTitle: "내보내고 닫기…")
                alert.addButton(withTitle: "저장 안 함").hasDestructiveAction = true
                switch alert.runModal() {
                case .alertSecondButtonReturn: return save(asCopy: true)
                case .alertThirdButtonReturn: return true
                default: return false
                }
            }
            rememberLayout()
            return true
        }
        guard dirty else { return true }
        showWindow(nil)
        let alert = NSAlert()
        alert.messageText = "변경 사항을 저장하시겠습니까?"
        alert.informativeText = window?.title ?? ""
        alert.addButton(withTitle: "저장")
        alert.addButton(withTitle: "취소").keyEquivalent = "\u{1b}"
        alert.addButton(withTitle: "저장 안 함").hasDestructiveAction = true
        switch alert.runModal() {
        case .alertFirstButtonReturn: return save()
        case .alertThirdButtonReturn: return true
        default: return false
        }
    }

    private var explicitClose = false
    private var keepSession = false

    @objc func closeTab(_ sender: Any?) {
        explicitClose = true
        window?.performClose(sender)
        explicitClose = false
    }

    override func showWindow(_ sender: Any?) {
        if !App.testing {
            if let window, window.isMiniaturized { window.deminiaturize(nil) }
            super.showWindow(sender)
        }
        app.proMenuItems.forEach { $0.isHidden = !pro }
    }

    func windowDidBecomeMain(_ notification: Notification) {
        app.proMenuItems.forEach { $0.isHidden = !pro }
        if !pro { app.scheduleSession() }
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        if !pro && !explicitClose && app.editors.filter({ !$0.pro }).count == 1 {
            keepSession = app.checkpoint()
            if keepSession { return true }
        }
        return canClose()
    }

    func windowWillClose(_ notification: Notification) {
        renderTimer?.invalidate()
        autoSave?.invalidate()
        app.editors.removeAll { $0 === self }
        if !pro && !keepSession && !app.quitting && !app.session.restoring {
            _ = app.checkpoint()
        }
    }

    func validateMenuItem(_ item: NSMenuItem) -> Bool {
        switch item.action {
        case #selector(noteCommand):
            guard pro, let catalogue else { return false }
            switch item.tag {
            case 3: return catalogue.canRemoveBook
            case 5, 7: return path != nil
            case 6: return path != nil && catalogue.books.count > 1
            default: return true
            }
        case #selector(copyToPro): return !pro
        case #selector(saveAs), #selector(saveDocument): return !pro || path != nil
        case #selector(mark): return pro && path != nil && !sourceScroll.isHidden
        case #selector(setMode):
            item.state = mode == item.tag ? .on : .off
            return pro && path != nil
        case #selector(toggleNavigation):
            item.state = navigation?.sizes.stacked == true ? .on : .off
            return pro
        case #selector(toggleWrap): item.state = wrap ? .on : .off
        default: break
        }
        return true
    }
}
