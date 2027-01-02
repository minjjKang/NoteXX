import AppKit

struct StickyState: Codable {
    var text = ""
    var proStem: String?
    var frame: NSRect
    var color = 0
    var pinned = false
    var hidden = false

    static func fit(_ frame: NSRect, in area: NSRect) -> NSRect {
        let width = min(max(frame.width, 240), area.width)
        let height = min(max(frame.height, 150), area.height)
        return NSRect(
            x: min(max(frame.minX, area.minX), area.maxX - width),
            y: min(max(frame.minY, area.minY), area.maxY - height),
            width: width, height: height)
    }
}

final class StickyWindow: NSWindowController, NSWindowDelegate, NSTextViewDelegate {
    private static let colors: [(String, Int)] = [
        ("노랑", 0xfff2b5), ("분홍", 0xffdce5), ("민트", 0xd3f4df),
        ("하늘", 0xd7ecff), ("보라", 0xe9dfff),
    ]
    unowned let app: App
    let textView = NSTextView()
    private let pin = NSButton()
    private let add = NSButton()
    private let more = NSButton()
    private let hide = NSButton()
    private var controls: [NSButton] { [add, pin, more, hide] }
    private var state: StickyState

    init(app: App, state: StickyState) {
        self.app = app
        self.state = state
        let window = NSWindow(
            contentRect: state.frame, styleMask: [.titled, .closable, .miniaturizable, .resizable],
            backing: .buffered, defer: false)
        super.init(window: window)
        window.title = "스티커 메모"
        window.titlebarAppearsTransparent = true
        window.titleVisibility = .hidden
        window.tabbingMode = .disallowed
        window.isReleasedWhenClosed = false
        window.appearance = NSAppearance(named: .aqua)
        window.minSize = NSSize(width: 240, height: 150)
        window.setFrame(state.frame, display: false)
        fitToScreen()

        for kind in [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton] {
            window.standardWindowButton(kind)?.isHidden = true
        }
        for (button, icon, label, target, action) in [
            (add, "plus", "새 스티커 메모", app as AnyObject, #selector(App.newSticky)),
            (pin, "pin", "항상 위", self, #selector(togglePin)),
            (more, "ellipsis.circle", "메모 옵션", self, #selector(options)),
            (hide, "xmark", "메모 숨기기", self, #selector(closeTab)),
        ] {
            button.title = ""
            button.imagePosition = .imageOnly
            button.image = NSImage(systemSymbolName: icon, accessibilityDescription: label)
            button.toolTip = label
            button.target = target
            button.action = action
            button.isBordered = false
            button.isHidden = true
        }
        // Keep the native draggable title bar and reserve fixed slots so hovering
        // never changes the size or scroll position of the text view.
        for (edge, group) in [(NSLayoutConstraint.Attribute.left, [add]), (.right, [pin, more, hide])] {
            let accessory = NSTitlebarAccessoryViewController()
            let strip = NSView(frame: NSRect(x: 0, y: 0, width: group.count * 28 + 8, height: 24))
            for (index, button) in group.enumerated() {
                button.frame = NSRect(x: index * 28 + (edge == .left ? 8 : 0), y: 0, width: 26, height: 24)
                button.autoresizingMask = [.minYMargin, .maxYMargin]
                strip.addSubview(button)
            }
            accessory.view = strip
            accessory.layoutAttribute = edge
            window.addTitlebarAccessoryViewController(accessory)
        }

        let scroll = NSScrollView()
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.drawsBackground = false
        window.contentView = scroll
        // Track the whole window, including the title bar and inactive notes.
        scroll.superview?.addTrackingArea(NSTrackingArea(
            rect: .zero, options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect],
            owner: self, userInfo: nil))
        textView.frame = scroll.contentView.bounds
        textView.autoresizingMask = [.width]
        textView.isVerticallyResizable = true
        textView.isHorizontallyResizable = false
        textView.textContainer?.widthTracksTextView = true
        textView.textContainerInset = NSSize(width: 10, height: 10)
        textView.isRichText = false
        textView.allowsUndo = true
        textView.drawsBackground = false
        textView.font = .systemFont(ofSize: 16)
        textView.string = state.text
        scroll.documentView = textView
        window.initialFirstResponder = textView
        applyStyle()
        textView.delegate = self
        window.delegate = self
    }

    required init?(coder: NSCoder) { return nil }

    override func mouseEntered(with event: NSEvent) {
        controls.forEach { $0.isHidden = false }
    }

    override func mouseExited(with event: NSEvent) {
        controls.forEach { $0.isHidden = true }
    }

    func snapshot() -> StickyState {
        var result = state
        result.text = textView.string
        if let window { result.frame = window.frame }
        return result
    }

    var needsMigration: Bool {
        state.proStem == nil && !state.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    func publish(deleting: Bool) throws -> String? {
        let text = textView.string
        guard deleting || needsMigration || text != state.text else { return nil }
        struct Published: Decodable { let stem: String? }
        var args: [String: Any] = [
            "path": app.dataFolder.path, "previous": state.text, "delete": deleting,
        ]
        if let stem = state.proStem {
            // Keep a pending Pro edit attached to its original file.
            let editing = app.editors.contains {
                $0.pro && $0.editingNote && $0.path?.hasSuffix("/스티커 메모/\(stem).md") == true
            }
            if !editing { args["stem"] = stem }
        }
        let result: Published = try Core().call("publishSticky", args, text: text)
        if !deleting {
            if let stem = result.stem { state.proStem = stem }
            state.text = text
        }
        return result.stem
    }

    private func fitToScreen() {
        guard let window, let area = (window.screen ?? NSScreen.main)?.visibleFrame else { return }
        window.setFrame(StickyState.fit(window.frame, in: area), display: false)
    }

    func reveal(restore: Bool = false) {
        if restore && state.hidden { return }
        state.hidden = false
        fitToScreen()
        if App.testing { return }
        if restore {
            window?.orderFront(nil)
        } else {
            if let window, window.isMiniaturized { window.deminiaturize(nil) }
            showWindow(nil)
        }
    }

    private func applyStyle() {
        if !Self.colors.indices.contains(state.color) { state.color = 0 }
        let rgb = Self.colors[state.color].1
        window?.backgroundColor = NSColor(
            srgbRed: CGFloat(rgb >> 16) / 255, green: CGFloat(rgb >> 8 & 255) / 255,
            blue: CGFloat(rgb & 255) / 255, alpha: 1)
        window?.level = state.pinned ? .floating : .normal
        pin.image = NSImage(
            systemSymbolName: state.pinned ? "pin.fill" : "pin", accessibilityDescription: "항상 위")
        pin.toolTip = state.pinned ? "항상 위 해제" : "항상 위"
    }

    @objc func togglePin(_ sender: Any?) {
        state.pinned.toggle()
        applyStyle()
        app.scheduleStickies()
    }

    @objc private func options(_ sender: NSButton) {
        let menu = NSMenu()
        for (i, color) in Self.colors.enumerated() {
            let item = menu.item(color.0, #selector(changeColor), tag: i, target: self)
            item.state = state.color == i ? .on : .off
        }
        menu.separator()
        menu.item("스티커 메모 모두 보기", #selector(App.showStickies), target: app)
        menu.item("메모 삭제…", #selector(deleteSticky), target: self)
        menu.popUp(positioning: nil, at: NSPoint(x: 0, y: sender.bounds.minY), in: sender)
    }

    @objc func changeColor(_ sender: NSMenuItem) {
        state.color = sender.tag
        applyStyle()
        app.scheduleStickies()
    }

    @objc private func deleteSticky(_ sender: Any?) {
        let alert = NSAlert()
        alert.messageText = "이 스티커 메모를 삭제할까요?"
        alert.informativeText = "연결된 Pro 노트도 휴지통으로 이동합니다. Pro에서 따로 수정한 노트는 남습니다."
        alert.addButton(withTitle: "취소").keyEquivalent = "\u{1b}"
        alert.addButton(withTitle: "삭제").hasDestructiveAction = true
        if alert.runModal() == .alertSecondButtonReturn { app.removeSticky(self) }
    }

    @objc func closeTab(_ sender: Any?) { window?.performClose(sender) }
    @objc func saveDocument(_ sender: Any?) { _ = app.saveStickies() }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        state.hidden = true
        if app.saveStickies() {
            controls.forEach { $0.isHidden = true }
            sender.orderOut(nil)
        } else {
            state.hidden = false
        }
        return false
    }

    func windowDidBecomeMain(_ notification: Notification) {
        app.proMenuItems.forEach { $0.isHidden = true }
    }

    func textDidChange(_ notification: Notification) { app.scheduleStickies() }
    func windowDidMove(_ notification: Notification) { app.scheduleStickies() }
    func windowDidResize(_ notification: Notification) { app.scheduleStickies() }
}

extension App {
    func restoreStickies() {
        do {
            stickies = try stickyArchive.read().map { StickyWindow(app: self, state: $0) }
            for note in stickies { note.reveal(restore: true) }
            if stickies.contains(where: { $0.needsMigration }) { _ = saveStickies() }
        } catch {
            let failure = EditorError(
                message: "스티커 메모를 열 수 없어 기존 파일을 그대로 보관합니다.\n\(error.localizedDescription)")
            stickyReadError = failure
            showError(failure)
        }
    }

    @objc func newSticky(_ sender: Any?) {
        if let stickyReadError { showError(stickyReadError); return }
        if !App.testing { NSApp.activate(ignoringOtherApps: true) }
        let area = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 800, height: 600)
        let offset = CGFloat(stickies.count % 8) * 24
        let frame = NSRect(x: area.maxX - 344 - offset, y: area.maxY - 304 - offset, width: 320, height: 280)
        let note = StickyWindow(app: self, state: StickyState(frame: frame))
        stickies.append(note)
        note.reveal()
        scheduleStickies()
    }

    @objc func showStickies(_ sender: Any?) {
        if let stickyReadError { showError(stickyReadError); return }
        let notes = stickies.filter { $0.textView.string.contains { !$0.isWhitespace } }
        guard !notes.isEmpty else { return }
        if !App.testing { NSApp.activate(ignoringOtherApps: true) }
        for note in notes { note.reveal() }
        scheduleStickies()
    }

    func scheduleStickies() {
        stickyDirty = true
        guard stickyTimer == nil && !quitting else { return }
        stickyTimer = Timer.scheduledTimer(withTimeInterval: 1, repeats: false) { [weak self] _ in
            _ = self?.saveStickies()
        }
    }

    func removeSticky(_ note: StickyWindow) {
        guard saveStickies(excluding: note) else { return }
        stickies.removeAll { $0 === note }
        note.close()
    }

    func saveStickies(excluding deleted: StickyWindow? = nil) -> Bool {
        stickyTimer?.invalidate()
        stickyTimer = nil
        var changed = [String]()
        defer {
            if !changed.isEmpty, let pro = editors.first(where: { $0.pro }) {
                pro.refreshStickies(changed)
            }
        }
        do {
            if let stickyReadError { throw stickyReadError }
            let kept = stickies.filter { $0 !== deleted }
            for note in kept {
                if let stem = try note.publish(deleting: false) { changed.append(stem) }
            }
            if let stem = try deleted?.publish(deleting: true) { changed.append(stem) }
            try stickyArchive.store(kept.map { $0.snapshot() })
            stickyDirty = false
            return true
        } catch {
            stickyDirty = true
            showError(EditorError(message: "스티커 메모를 저장하지 못했습니다.\n\(error.localizedDescription)"))
            return false
        }
    }
}
