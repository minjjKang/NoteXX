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
        private func testEditions(in folder: URL) throws {
            let lightApp = App(edition: .light)
            let proApp = App(edition: .pro)
            for app in [lightApp, proApp] {
                app.dataFolder = folder
                app.launched = true
                let file = try require(app.makeMenu().item(withTitle: "파일")?.submenu)
                try expect((file.item(withTitle: "새 Light 탭") == nil) == app.isPro)
                try expect((file.item(withTitle: "Pro에 노트로 복사") == nil) == app.isPro)
            }
            try expect(lightApp.edition?.other == .pro && proApp.edition?.other == .light)
            lightApp.openEdition(pro: lightApp.isPro, files: [])
            let editor = try require(lightApp.editors.first)
            let draft = "두 앱 사이의 미저장 글 💡"
            editor.source.insertText(draft, replacementRange: NSRange(location: 0, length: 0))
            try lightApp.session.write(lightApp.editors)
            let snapshot = try Data(contentsOf: lightApp.session.file)
            try expect(proApp.applicationShouldHandleReopen(NSApp, hasVisibleWindows: false))
            let notebook = try require(proApp.editors.first)
            try expect(notebook.pro && proApp.editors.count == 1)
            let transfer = try NoteCopy(title: "전달", text: editor.source.string).write()
            defer { try? FileManager.default.removeItem(at: transfer) }
            proApp.application(NSApp, open: [transfer])
            try expect(proApp.editors.count == 1 && notebook.source.string == draft)
            try expect(!FileManager.default.fileExists(atPath: transfer.path))
            try expect(editor.dirty && !editor.pro && lightApp.editors.count == 1)
            notebook.close()
            try expect(proApp.applicationShouldHandleReopen(NSApp, hasVisibleWindows: false))
            try expect(proApp.editors.count == 1 && proApp.editors.first?.pro == true)
            try expect(proApp.applicationShouldTerminate(NSApp) == .terminateNow)
            try expect(try Data(contentsOf: lightApp.session.file) == snapshot)
            for item in proApp.editors { item.close() }
            try expect(lightApp.applicationShouldTerminate(NSApp) == .terminateNow)
            editor.close()
            try expect(NSApp.windows.allSatisfy { !$0.isVisible } && !NSApp.isActive)
        }

        func testWindows() {
            let tmp = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            dataFolder = tmp
            session = LightSession(folder: tmp)
            do {
                try FileManager.default.createDirectory(at: tmp, withIntermediateDirectories: true)
                defer { try? FileManager.default.removeItem(at: tmp) }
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
                let first = light()
                try expect(first.window is LightWindow)
                try first.load("load", ["path": url.path])
                first.window?.contentView?.layoutSubtreeIfNeeded()
                try expect(first.sourceScroll.frame.width > 400 && first.sourceScroll.frame.height > 200)
                first.mode = 1
                first.updateMode()
                try expect(first.mode == 0 && first.panes.arrangedSubviews.count == 1)
                try expect(
                    first.window?.toolbar?.items.contains { $0.itemIdentifier.rawValue == "view" } == false)
                try expect(proMenuItems.count == 6 && proMenuItems.allSatisfy { $0.isHidden })
                first.source.insertText("추가 ", replacementRange: NSRange(location: 0, length: 0))
                try expect(first.dirty && first.save())
                let saved = try String(contentsOf: url, encoding: .utf8)
                try expect(saved == "추가 " + input)
                let second = light()
                let draft = "복원할 초안 💡"
                second.source.insertText(draft, replacementRange: NSRange(location: 0, length: 0))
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
                let pro = try require(openPro())
                try expect(!(pro.window is LightWindow))
                pro.change("newNote")
                try expect(pro.sourceScroll.frame.width > 200 && pro.sourceScroll.frame.height > 200)
                pro.source.insertText("# 기록\n- [ ] 확인", replacementRange: NSRange(location: 0, length: 0))
                try expect(pro.dirty)
                RunLoop.main.run(until: Date().addingTimeInterval(1.2))
                try expect(!pro.dirty)
                let disk = try String(contentsOfFile: require(pro.path), encoding: .utf8)
                try expect(disk.contains("기록") && pro.preview.string.contains("확인"))
                pro.titleField.stringValue = "작업 일지"
                try expect(pro.commitNote())
                try expect(pro.path?.hasSuffix("작업 일지.md") == true)
                let check = (pro.preview.string as NSString).range(of: "☐")
                try expect(check.location != NSNotFound)
                let taskLink = try require(
                    pro.preview.textStorage?.attribute(.link, at: check.location, effectiveRange: nil))
                _ = pro.textView(pro.preview, clickedOnLink: taskLink, at: check.location)
                try expect(pro.source.string.contains("[x]") && pro.commitNote())
                let previous = pro.path
                try pro.load("newBook", ["name": "보관", "child": true])
                try expect(pro.path == nil)
                let results: Catalogue = try pro.core.call("search", ["name": "확인"])
                try expect(results.notes.count == 1)
                try pro.load("note", ["index": 0])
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
                try testEditions(in: tmp.appendingPathComponent("Editions"))
                print("NoteXX background AppKit tests passed")
            } catch {
                FileHandle.standardError.write(Data((error.localizedDescription + "\n").utf8))
                exit(EXIT_FAILURE)
            }

        }
    }
#endif
