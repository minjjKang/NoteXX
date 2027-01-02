#if DEBUG
    import AppKit
    import CryptoKit

    private func expect(_ condition: Bool, line: Int = #line) throws {
        if !condition { throw EditorError(message: "AppKit test failed at Tests.swift line \(line)") }
    }

    private func require<T>(_ value: T?, line: Int = #line) throws -> T {
        guard let value else { throw EditorError(message: "Missing test value at Tests.swift line \(line)") }
        return value
    }

    extension App {
        private func contextMenu(_ table: NSTableView, row: Int) throws -> NSMenu? {
            let window = try require(table.window)
            let rect = row < 0 ? NSRect(x: 0, y: -20, width: 10, height: 10) : table.rect(ofRow: row)
            let point = NSPoint(x: rect.midX, y: rect.midY)
            let event = try require(
                NSEvent.mouseEvent(
                    with: .rightMouseDown, location: table.convert(point, to: nil), modifierFlags: [],
                    timestamp: 0, windowNumber: window.windowNumber, context: nil, eventNumber: 1,
                    clickCount: 1, pressure: 1))
            return table.menu(for: event)
        }

        private func testNavigation(_ editor: EditorWindow) throws {
            let nav = try require(editor.navigation)
            let window = try require(editor.window)
            let item = try require(
                proMenuItems.first { $0.action == #selector(EditorWindow.toggleNavigation) })
            func frame(_ view: NSView) -> NSRect { view.convert(view.bounds, to: nav) }
            let books = try require(editor.books.enclosingScrollView)
            let notes = try require(editor.notes.enclosingScrollView)
            func drag(_ x: CGFloat, _ y: CGFloat, dx: CGFloat = 0, dy: CGFloat = 0) throws {
                let point = NSPoint(x: x, y: y)
                let grip = try require(nav.hitTest(nav.convert(point, to: nav.superview)))
                func event(_ type: NSEvent.EventType, _ point: NSPoint) throws -> NSEvent {
                    try require(
                        NSEvent.mouseEvent(
                            with: type, location: nav.convert(point, to: nil), modifierFlags: [],
                            timestamp: 0, windowNumber: window.windowNumber, context: nil, eventNumber: 1,
                            clickCount: 1, pressure: 1))
                }
                let end = NSPoint(x: x + dx, y: y + dy)
                grip.mouseDown(with: try event(.leftMouseDown, point))
                grip.mouseDragged(with: try event(.leftMouseDragged, end))
                grip.mouseUp(with: try event(.leftMouseUp, end))
            }
            try expect(editor.validateMenuItem(item) && item.state == .off)
            try expect(frame(books).width > 140 && frame(books).maxX <= frame(notes).minX)
            try expect(frame(notes).width > 175 && frame(notes).maxX <= frame(editor.panes).minX)
            try expect(frame(editor.search).minX >= frame(books).maxX)
            editor.search.stringValue = "기록"
            let initial = nav.sizes
            try drag(CGFloat(initial.books), 180, dx: 22)
            try expect(nav.sizes.books == initial.books + 22 && nav.sizes.notes == initial.notes)
            try drag(CGFloat(nav.sizes.books + nav.sizes.notes), 180, dx: 35)
            let columns = nav.sizes
            try expect(columns.notes == initial.notes + 35 && columns.books == initial.books + 22)
            try expect(frame(editor.panes).minX == CGFloat(columns.books + columns.notes))
            let selection = editor.source.selectedRange()
            editor.toggleNavigation(nil)
            try expect(editor.validateMenuItem(item) && item.state == .on)
            try expect(frame(books).maxY <= frame(notes).minY && frame(notes).minX == frame(books).minX)
            try expect(nav.sizes.books == 224 && frame(notes).width == 224)
            try expect(frame(editor.search).maxY <= frame(books).minY && editor.search.stringValue == "기록")
            let top = nav.sizes.height
            try drag(90, CGFloat(top), dy: 23)
            try drag(224, 150, dx: 41)
            try expect(nav.sizes.height == top + 23 && frame(books).width == 265 && frame(notes).width == 265)
            try expect(editor.dirty && editor.source.selectedRange() == selection)
            let other = Core()
            let _: Document = try other.call("library", ["path": dataFolder.path])
            let saved = other.navigation(in: nav.bounds.size)
            try expect(saved.stacked && saved.books == 265 && saved.height == top + 23)
            editor.toggleNavigation(nil)
            try expect(nav.sizes.books == columns.books && nav.sizes.notes == columns.notes)
            try expect(frame(editor.search).minX >= frame(books).maxX && editor.search.stringValue == "기록")
            editor.search.stringValue = ""
            let oldFrame = window.frame
            window.setFrame(NSRect(x: 0, y: 0, width: 800, height: 420), display: false)
            window.contentView?.layoutSubtreeIfNeeded()
            try expect(
                frame(editor.panes).width >= 380 && frame(books).height > 100 && frame(notes).height > 100)
            window.setFrame(oldFrame, display: false)
            window.contentView?.layoutSubtreeIfNeeded()
            try expect(frame(editor.panes).minX == CGFloat(columns.books + columns.notes))
            try expect(!window.isVisible && !NSApp.isActive)
        }

        private func testStickies(_ dock: NSMenu) throws {
            let area = NSRect(x: -800, y: 40, width: 800, height: 600)
            let offscreen = NSRect(x: 2000, y: 3000, width: 1400, height: 100)
            try expect(StickyState.fit(offscreen, in: area) == NSRect(x: -800, y: 490, width: 800, height: 150))
            restoreStickies()
            try expect(stickies.isEmpty)
            dock.performActionForItem(at: 4)
            try expect(stickies.isEmpty && stickyTimer == nil)
            let pro = try require(openPro())
            let originalBook = pro.catalogue?.leaf
            defer { pro.close() }
            dock.performActionForItem(at: 3)
            let first = try require(stickies.first)
            let window = try require(first.window)
            for kind in [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton] {
                try expect(window.standardWindowButton(kind)?.isHidden != false)
            }
            let buttons = window.titlebarAccessoryViewControllers.flatMap {
                $0.view.subviews.compactMap { $0 as? NSButton }
            }
            try expect(buttons.count == 4 && buttons.allSatisfy { $0.isHidden })
            let event = try require(NSEvent.enterExitEvent(
                with: .mouseEntered, location: .zero, modifierFlags: [], timestamp: 0,
                windowNumber: window.windowNumber, context: nil, eventNumber: 1, trackingNumber: 1, userData: nil))
            first.mouseEntered(with: event)
            try expect(buttons.allSatisfy { !$0.isHidden })
            first.mouseExited(with: event)
            try expect(buttons.allSatisfy { $0.isHidden })
            try expect(first.textView.frame.width > 200 && !first.textView.isRichText)
            stickyTimer?.fire()
            try expect(!stickyDirty && stickyTimer == nil)
            first.textView.insertText("외출 전 💡\n창문 닫기", replacementRange: NSRange(location: 0, length: 0))
            try expect(stickyDirty && stickyTimer != nil)
            stickyTimer?.fire()
            try expect(try stickyArchive.read().first?.text == first.textView.string)
            try expect(pro.catalogue?.leaf == originalBook)
            let index = try require(pro.catalogue?.books.firstIndex(of: "스티커 메모"))
            try pro.load("book", ["index": index])
            try expect(pro.catalogue?.notes == ["외출 전 💡"] && pro.source.string == first.textView.string)
            let originalPath = pro.path
            first.togglePin(nil)
            let pink = NSMenuItem()
            pink.tag = 1
            first.changeColor(pink)
            window.setContentSize(NSSize(width: 285, height: 225))
            let frame = window.frame
            try expect(window.level == .floating && stickyDirty && stickyTimer != nil)
            newSticky(nil)
            let other = try require(stickies.last)
            try expect(other !== first && other.textView.string.isEmpty)
            try expect(!other.windowShouldClose(try require(other.window)))
            first.mouseEntered(with: event)
            let hide = try require(buttons.first { $0.toolTip == "메모 숨기기" })
            hide.performClick(nil)
            try expect(first.snapshot().hidden && buttons.allSatisfy { $0.isHidden })
            try expect(!stickyDirty && stickyTimer == nil)
            try pro.load("reload")
            try expect(pro.path == originalPath && pro.source.string == first.textView.string)
            try expect(pro.catalogue?.notes.count == 1)
            let bytes = try Data(contentsOf: stickyArchive.file)
            try expect(bytes.range(of: Data("창문 닫기".utf8)) == nil)
            try expect(!FileManager.default.fileExists(atPath: session.file.path))
            for note in stickies { note.close() }
            stickies.removeAll()
            restoreStickies()
            let restored = try require(stickies.first)
            let state = restored.snapshot()
            try expect(stickies.count == 2 && state.hidden && state.pinned && state.color == 1)
            try expect(state.frame == frame && state.text == "외출 전 💡\n창문 닫기")
            let restoredWindow = try require(restored.window)
            try expect(restoredWindow.level == .floating && !restoredWindow.isVisible)
            dock.performActionForItem(at: 4)
            try expect(!restored.snapshot().hidden && stickies.count == 2)
            let blank = try require(stickies.last)
            try expect(blank.snapshot().hidden)
            restored.textView.string = "장보기\n포도"
            try expect(saveStickies())
            try expect(pro.catalogue?.notes == ["장보기"] && pro.path == originalPath)
            try expect(pro.source.string == restored.textView.string)
            removeSticky(restored)
            try expect(pro.path == nil && pro.catalogue?.notes.isEmpty == true)
            try expect(try stickyArchive.read().count == 1)
            blank.textView.string = " \t\n　"
            dock.performActionForItem(at: 4)
            try expect(blank.snapshot().hidden && stickies.count == 1 && stickyTimer == nil)
            removeSticky(blank)
            try expect(try stickyArchive.read().isEmpty && stickyTimer == nil)

            // Earlier archives have no Pro link, including notes closed before upgrading.
            let old = StickyState(text: "닫힌 메모", frame: frame, hidden: true)
            try stickyArchive.store([old])
            restoreStickies()
            try expect(try stickyArchive.read().first?.proStem != nil)
            try expect(pro.source.string == old.text && pro.catalogue?.notes.count == 1)
            let migrated = try require(stickies.first)
            try expect(migrated.snapshot().hidden)
            pro.source.insertText("추가", replacementRange: NSRange(location: 0, length: 0))
            let draft = pro.source.string
            let selection = pro.source.selectedRange()
            migrated.textView.string = "스티커에서 동시에 수정"
            try expect(saveStickies())
            try expect(pro.dirty && pro.source.string == draft && pro.source.selectedRange() == selection)
            try expect(pro.catalogue?.notes.count == 2 && pro.commitNote())
            removeSticky(migrated)
            try expect(pro.catalogue?.notes.count == 1 && pro.source.string == draft)
            try pro.load("book", ["index": 0])
        }

        private func testPreferences(light: EditorWindow, pro: EditorWindow, defaults: UserDefaults) throws {
            let window = try require(settingsWindow.window)
            try expect(window.title == "NoteXX 설정" && window.tabbingMode == .disallowed)
            try expect(window.windowController === settingsWindow)
            let content = try require(window.contentView)
            content.layoutSubtreeIfNeeded()
            try expect(content.bounds.width >= 500)
            try expect(light.source.font?.pointSize == 17 && pro.source.font?.pointSize == 17)
            preferences.setSeparate(true, usingPro: false)
            var changes = 0
            let observer = preferences.objectWillChange.sink { changes += 1 }
            pro.toggleWrap(nil)
            observer.cancel()
            try expect(changes == 1)
            let menuItem = NSMenuItem(title: "자동 줄 바꿈", action: #selector(EditorWindow.toggleWrap), keyEquivalent: "")
            try expect(pro.validateMenuItem(menuItem) && menuItem.state == .off)
            try expect(light.validateMenuItem(menuItem) && menuItem.state == .on)
            preferences.edit(pro: true) { $0.size = 90 }
            try expect(light.wrap && !pro.wrap && pro.source.isHorizontallyResizable)
            try expect(light.source.font?.pointSize == 17 && pro.source.font?.pointSize == 72)
            preferences.dateFormat = "YYYYMMDD"
            let restored = Preferences(app: self, defaults: defaults)
            try expect(restored.separate && restored.dateFormat == "YYYYMMDD")
            try expect(restored.style(pro: true) == EditorStyle(size: 72, wrap: false))
            preferences.setSeparate(false, usingPro: true)
            try expect(!light.wrap && light.source.font?.pointSize == 72)
            preferences.edit(pro: false) { $0 = EditorStyle() }
            try expect(light.wrap && pro.wrap && pro.source.font?.pointSize == 15)
        }

        func testWindows() {
            let tmp = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            dataFolder = tmp
            session = LightSession(folder: tmp)
            do {
                try FileManager.default.createDirectory(at: tmp, withIntermediateDirectories: true)
                defer { try? FileManager.default.removeItem(at: tmp) }
                let suite = UUID().uuidString
                let defaults = try require(UserDefaults(suiteName: suite))
                defer { defaults.removePersistentDomain(forName: suite) }
                defaults.set(17, forKey: "fontSize")
                preferences = Preferences(app: self, defaults: defaults)
                let url = tmp.appendingPathComponent("테스트.md")
                let input = "# 한글 💡\r\n\r\n- [ ] 확인\n"
                try Data(input.utf8).write(to: url)
                func tab(_ key: String, _ flags: NSEvent.ModifierFlags, _ current: Int = 0) -> Int? {
                    LightWindow.tabIndex(key: key, modifiers: flags, current: current, count: 3)
                }
                try expect(tab("2", .command) == 1 && tab("4", .command) == nil)
                try expect(tab("0", .command) == nil && tab("1", [.command, .shift]) == nil)
                try expect(tab("\t", .control) == 1 && tab("\t", .control, 2) == 0)
                try expect(tab("\u{19}", [.control, .shift]) == 2 && tab("\t", []) == nil)
                // A legacy file must never trigger an automatic Keychain lookup or be overwritten.
                let oldData = Data("legacy test".utf8)
                try oldData.write(to: session.legacyFile)
                let dock = try require(applicationDockMenu(NSApp))
                try expect(dock.items.map(\.title) == ["Light", "Pro", "", "새 스티커 메모", "스티커 메모 모두 보기"])
                try testStickies(dock)
                dock.performActionForItem(at: 0)
                dock.performActionForItem(at: 0)
                try expect(editors.count == 1 && !NSApp.isActive)
                let first = try require(editors.first)
                try expect(first.window is LightWindow)
                try expect(first.window?.title == "NoteXX")
                try expect(first.window?.tab.title == "제목 없음")
                first.source.insertText("가", replacementRange: NSRange(location: 0, length: 0))
                try expect(first.dirty && first.window?.tab.title == "가")
                first.source.selectAll(nil)
                first.source.insertDateTime(nil)
                try expect(!first.source.string.isEmpty && !first.source.string.contains("가"))
                let sample = Calendar(identifier: .gregorian).date(from: DateComponents(
                    year: 2027, month: 1, day: 2, hour: 8, minute: 5, second: 9))!
                try expect(try first.core.dateText("YYYYMMDD HH:mm:ss", now: sample) == "20270102 08:05:09")
                first.source.selectAll(nil)
                first.source.deleteBackward(nil)
                try expect(first.isBlank && !first.dirty && first.canClose())
                try expect(first.window?.tab.title == "제목 없음")
                try expect(try LightTab(first).draft == nil)
                try first.load("load", ["path": url.path])
                first.source.selectAll(nil)
                first.source.deleteBackward(nil)
                try expect(first.window?.tab.title == url.lastPathComponent)
                try expect(first.source.string.isEmpty && first.dirty && !first.isBlank)
                try first.load("load", ["path": url.path])
                first.window?.contentView?.layoutSubtreeIfNeeded()
                try expect(first.sourceScroll.frame.width > 400 && first.sourceScroll.frame.height > 200)
                first.mode = 1
                first.updateMode()
                try expect(first.mode == 0 && first.panes.arrangedSubviews.count == 1)
                try expect(
                    first.window?.toolbar?.items.contains { $0.itemIdentifier.rawValue == "view" } == false)
                try expect(proMenuItems.count == 8 && proMenuItems.allSatisfy { $0.isHidden })
                first.source.insertText("추가 ", replacementRange: NSRange(location: 0, length: 0))
                try expect(first.dirty && first.save())
                let saved = try String(contentsOf: url, encoding: .utf8)
                try expect(saved == "추가 " + input)
                let second = light()
                let draft = "복원할 초안 💡\n본문"
                second.source.insertText(draft, replacementRange: NSRange(location: 0, length: 0))
                try expect(second.window?.tab.title == "복원할 초안 💡")
                try expect(second.window?.title == "NoteXX")
                second.source.setSelectedRange(NSRange(location: 2, length: 3))
                let third = light()
                let other = tmp.appendingPathComponent("보관.txt")
                try Data("이전".utf8).write(to: other)
                try third.load("load", ["path": other.path])
                first.source.insertText("변경", replacementRange: NSRange(location: 0, length: 0))
                try expect(editors.allSatisfy { $0.window?.isVisible == false })
                try session.write(editors)
                let encrypted = try Data(contentsOf: session.file)
                try expect(encrypted.range(of: Data(draft.utf8)) == nil)
                let fm = FileManager.default
                for (file, mode) in [(session.folder, 0o700), (session.keyFile, 0o600)] {
                    let attrs = try fm.attributesOfItem(atPath: file.path)
                    try expect(attrs[.posixPermissions] as? Int == mode)
                }
                try expect(try Data(contentsOf: session.legacyFile) == oldData)
                let keyData = try Data(contentsOf: session.keyFile)
                try expect(keyData.count == 32)
                session = LightSession(folder: tmp)
                let groups = try session.read()
                try expect(groups.count == 3 && groups[1].first?.draft?.text == draft)
                // Exercise grouped restoration without ordering native tab windows on screen.
                try session.store([groups.flatMap { $0 }])
                try expect(try Data(contentsOf: session.keyFile) == keyData)
                try fm.setAttributes([.posixPermissions: 0o644], ofItemAtPath: session.keyFile.path)
                try expect((try? session.read()) == nil)
                try fm.setAttributes([.posixPermissions: 0o600], ofItemAtPath: session.keyFile.path)
                let savedKey = tmp.appendingPathComponent("saved-key")
                try fm.moveItem(at: session.keyFile, to: savedKey)
                try expect((try? session.read()) == nil)
                try expect((try? session.store(groups)) == nil)
                try expect(!fm.fileExists(atPath: session.keyFile.path))
                try fm.createSymbolicLink(at: session.keyFile, withDestinationURL: savedKey)
                try expect((try? session.read()) == nil)
                try fm.removeItem(at: session.keyFile)
                try fm.moveItem(at: savedKey, to: session.keyFile)
                try Data("외부 변경 사항".utf8).write(to: url)
                try Data("최신".utf8).write(to: other)
                session.restoring = true
                for editor in editors { editor.close() }
                session.restoring = false
                restoreLight()
                try expect(editors.count == 3 && editors[1].source.string == draft)
                try expect(editors[1].window?.tab.title == "복원할 초안 💡")
                try expect(editors[1].source.selectedRange() == NSRange(location: 2, length: 3))
                try expect(editors[0].source.string.hasPrefix("변경추가") && editors[0].dirty)
                try expect(editors[2].source.string == "최신" && !editors[2].dirty)
                let savedAgain: ResultInfo = try editors[0].core.call(
                    "save", ["path": url.path, "overwrite": false, "export": false],
                    text: editors[0].source.string)
                try expect(savedAgain.conflict == true)
                let legacyKey = SymmetricKey(size: .bits256)
                let plain = try PropertyListEncoder().encode([[try LightTab(second)]])
                let box = try AES.GCM.seal(plain, using: legacyKey)
                try require(box.combined).write(to: session.legacyFile)
                try expect((try? importLegacySession(using: SymmetricKey(size: .bits256))) == nil)
                try expect(editors.count == 3 && fm.fileExists(atPath: session.legacyFile.path))
                try importLegacySession(using: legacyKey)
                try expect(editors.count == 4 && editors.last?.source.string == draft)
                try expect(!fm.fileExists(atPath: session.legacyFile.path))
                try expect(try LightSession(folder: tmp).read().flatMap { $0 }.count == 4)
                let blank = light()
                switchToPro(from: blank)
                try expect(editors.count == 5 && !editors.contains { $0 === blank })
                let restoredDraft = editors[1]
                switchToPro(from: restoredDraft)
                try expect(editors.contains { $0 === restoredDraft } && restoredDraft.source.string == draft)
                dock.performActionForItem(at: 1)
                try expect(proMenuItems.allSatisfy { !$0.isHidden })
                dock.performActionForItem(at: 0)
                try expect(proMenuItems.allSatisfy { $0.isHidden })
                dock.performActionForItem(at: 1)
                try expect(editors.count == 5 && !NSApp.isActive)
                let pro = try require(editors.first(where: { $0.pro }))
                try expect(!(pro.window is LightWindow))
                pro.change("newNote")
                try expect(pro.sourceScroll.frame.width > 200 && pro.sourceScroll.frame.height > 200)
                pro.source.insertText("# 기록\n- [ ] 확인", replacementRange: NSRange(location: 0, length: 0))
                try expect(pro.dirty)
                try testPreferences(light: restoredDraft, pro: pro, defaults: defaults)
                try testNavigation(pro)
                RunLoop.main.run(until: Date().addingTimeInterval(1.2))
                try expect(!pro.dirty)
                let disk = try String(contentsOfFile: require(pro.path), encoding: .utf8)
                try expect(disk.contains("기록") && pro.preview.string.contains("확인"))
                try expect(!pro.titleField.isBordered && pro.titleField.focusRingType == .none)
                pro.titleField.stringValue = "작업 일지"
                try expect(pro.commitNote())
                try expect(pro.path?.hasSuffix("작업 일지.md") == true)
                let check = (pro.preview.string as NSString).range(of: "☐")
                try expect(check.location != NSNotFound)
                let markerColor = try require(
                    pro.preview.textStorage?.attribute(.foregroundColor, at: check.location, effectiveRange: nil)
                        as? NSColor)
                try expect(markerColor.alphaComponent == 0 && pro.preview.linkTextAttributes?.isEmpty == true)
                let taskLink = try require(
                    pro.preview.textStorage?.attribute(.link, at: check.location, effectiveRange: nil))
                _ = pro.textView(pro.preview, clickedOnLink: taskLink, at: check.location)
                try expect(pro.source.string.contains("[x]") && pro.commitNote())
                pro.render()
                try expect((pro.preview.string as NSString).character(at: check.location) == 0x2611)
                let previous = pro.path
                try pro.load("newBook", ["name": "보관", "child": true])
                try expect(pro.path == nil)
                let child = try require(pro.catalogue?.book)
                let bookMenu = try require(contextMenu(pro.books, row: child))
                bookMenu.update()
                try expect(bookMenu.items.filter { !$0.isSeparatorItem }.map(\.tag) == [0, 1, 2, 8, 9, 10, 3])
                try expect(bookMenu.items.last?.isEnabled == true)
                try expect(contextMenu(pro.notes, row: -1) == nil)
                pro.search.stringValue = "확인"
                pro.controlTextDidChange(Notification(name: NSControl.textDidChangeNotification, object: pro.search))
                try expect(pro.catalogue?.notes.count == 1)
                let noteMenu = try require(contextMenu(pro.notes, row: 0))
                noteMenu.update()
                try expect(noteMenu.items.map(\.title) == ["노트 제목 변경", "노트 이동…", "사본 내보내기…", "", "휴지통으로 이동…"])
                try expect(noteMenu.items.filter { !$0.isSeparatorItem }.allSatisfy { $0.target === pro && $0.isEnabled })
                try expect(noteMenu.items[2].action == #selector(EditorWindow.saveAs))
                try expect(pro.path == previous && pro.search.stringValue == "확인")
                let parent = try require(pro.catalogue?.book)
                _ = try require(contextMenu(pro.books, row: child))
                try expect(pro.path == nil && pro.search.stringValue.isEmpty)
                let parentMenu = try require(contextMenu(pro.books, row: parent))
                parentMenu.update()
                try expect(parentMenu.items.last?.isEnabled == false)
                try expect(pro.path == previous && pro.source.string.contains("[x]"))

                try expect(proMenuItems.allSatisfy { !$0.isHidden })
                let pasteboard = NSPasteboard.withUniqueName()
                defer { pasteboard.releaseGlobally() }
                let imageData = try Data(contentsOf: URL(fileURLWithPath: "assets/notexx.png"))
                pasteboard.setData(imageData, forType: .png)
                try expect(!first.pasteImage(from: pasteboard))
                pro.mode = 0
                pro.updateMode()
                pro.source.setSelectedRange(NSRange(location: pro.source.string.utf16.count, length: 0))
                try expect(pro.pasteImage(from: pasteboard) && pro.mode == 1)
                pro.render()
                let uri = String(try require(pro.source.string.split(separator: "(").last).dropLast())
                let attachmentRange = (pro.preview.string as NSString).range(of: "\u{fffc}")
                try expect(attachmentRange.location != NSNotFound)
                let file = String(uri.dropFirst("notexx-image:".count))
                let link = ImageLink(
                    uri: uri, file: file, width: nil,
                    offset: (pro.source.string as NSString).range(of: uri).location, alt: "이미지")
                pro.resizeImage(link, width: 120)
                try expect(pro.source.string.contains("#width=120)"))
                let location = (pro.preview.string as NSString).range(of: "\u{fffc}").location
                try expect(location != NSNotFound)
                let attachment = try require(
                    pro.preview.textStorage?.attribute(.attachment, at: location, effectiveRange: nil)
                        as? NSTextAttachment)
                try expect(attachment.bounds.width == 120 && attachment.bounds.height == 120)
                try expect(pro.commitNote())
                try pro.load("reload")
                try expect(
                    pro.source.string.contains("#width=120)") && pro.preview.string.contains("\u{fffc}"))
                let resized = ImageLink(
                    uri: uri + "#width=120", file: file, width: 120, offset: link.offset, alt: "이미지")
                pro.resizeImage(resized, width: nil)
                try expect(!pro.source.string.contains("#width"))
                try expect(pro.canClose())
                try expect(NSApp.windows.allSatisfy { !$0.isVisible } && !NSApp.isActive)
                pro.close()
                session.restoring = true
                for editor in editors { editor.close() }
                session.timer?.invalidate()
                session.restoring = false
                print("NoteXX background AppKit tests passed")
            } catch {
                FileHandle.standardError.write(Data((error.localizedDescription + "\n").utf8))
                exit(EXIT_FAILURE)
            }

        }
    }
#endif
