import AppKit

final class LibraryTableView: NSTableView {
    override func menu(for event: NSEvent) -> NSMenu? {
        let row = row(at: convert(event.locationInWindow, from: nil))
        guard row >= 0, let editor = delegate as? EditorWindow,
            editor.selectLibraryRow(self, row: row)
        else { return nil }
        return editor.libraryMenu(for: self)
    }
}

extension EditorWindow: NSTableViewDataSource, NSTableViewDelegate, NSSearchFieldDelegate {
    func numberOfRows(in tableView: NSTableView) -> Int {
        guard let catalogue else { return 0 }
        return tableView === books ? catalogue.books.count : catalogue.notes.count
    }

    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        guard let catalogue else { return nil }
        let book = tableView === books
        let title = book ? catalogue.books[row] : catalogue.notes[row]
        let cell = NSTableCellView()
        let label = NSTextField(labelWithString: title)
        label.lineBreakMode = .byTruncatingTail
        let icon = NSImageView(
            image: NSImage(systemSymbolName: book ? "folder" : "doc.text", accessibilityDescription: nil)!)
        icon.contentTintColor = book ? .controlAccentColor : .secondaryLabelColor
        let line = NSStackView(views: [icon, label])
        line.fill(cell, inset: 3)
        cell.textField = label
        cell.imageView = icon
        cell.toolTip = title
        return cell
    }

    var editingNote: Bool {
        dirty || source.hasMarkedText() || titleField.stringValue != (catalogue?.title ?? "")
    }

    func refreshStickies(_ stems: [String]) {
        struct Update: Decodable {
            let catalogue: Catalogue?
            let document: Document?
        }
        do {
            let editing = editingNote
            let update: Update = try core.call(
                "refreshStickies", ["stems": stems, "query": search.stringValue, "dirty": editing],
                text: editing ? source.string : "")
            if let doc = update.document { apply(doc, "note") }
            if let data = update.catalogue { showCatalogue(data) }
        } catch {
            status.stringValue = "스티커 메모 목록을 새로 고쳐 주세요."
        }
    }

    func showCatalogue(_ data: Catalogue) {
        let wasLoading = loading
        loading = true
        catalogue = data
        for (table, index) in [(books, Optional(data.book)), (notes, data.note)] {
            table.reloadData()
            if let index {
                table.selectRowIndexes(IndexSet(integer: index), byExtendingSelection: false)
                table.scrollRowToVisible(index)
            } else {
                table.deselectAll(nil)
            }
        }
        loading = wasLoading
    }

    func tableViewSelectionDidChange(_ notification: Notification) {
        guard !loading, let table = notification.object as? NSTableView, table.selectedRow >= 0 else {
            return
        }
        selectLibraryRow(table, row: table.selectedRow)
    }

    @discardableResult
    func selectLibraryRow(_ table: NSTableView, row: Int) -> Bool {
        guard !loading, let catalogue else { return false }
        let book = table === books
        if book ? (row == catalogue.book && search.stringValue.isEmpty) : row == catalogue.note {
            if table.selectedRow != row {
                table.selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
            }
            return true
        }
        return change(book ? "book" : "note", ["index": row])
    }

    func libraryMenu(for table: NSTableView) -> NSMenu {
        let menu = NSMenu()
        func command(_ tag: Int) {
            menu.item(Self.noteTitles[tag], #selector(noteCommand), tag: tag, target: self)
        }
        if table === books {
            command(0)
            command(1)
            command(2)
            menu.separator()
            command(8)
            command(9)
            command(10)
            menu.separator()
            command(3)
        } else {
            command(5)
            command(6)
            menu.item("사본 내보내기…", #selector(saveAs), target: self)
            menu.separator()
            command(7)
        }
        return menu
    }

    func controlTextDidChange(_ obj: Notification) {
        guard obj.object as? NSSearchField === search else { return }
        do {
            let result: Catalogue = try core.call("search", ["name": search.stringValue], text: source.string)
            showCatalogue(result)
        } catch { showError(error) }
    }

    func commitNote() -> Bool {
        if dirty && !save() { return false }
        guard let old = catalogue?.title else { return true }
        let name = titleField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        guard name != old else { return true }
        do {
            let info: ResultInfo = try core.call("title", ["name": name], text: source.string)
            if let changed = info.catalogue {
                path = info.path
                titleField.stringValue = changed.title ?? ""
                showCatalogue(changed)
            }
            return true
        } catch {
            showError(error)
            window?.makeFirstResponder(titleField)
            return false
        }
    }

    @discardableResult
    func change(_ op: String, _ args: [String: Any] = [:], text: String = "") -> Bool {
        if commitNote() {
            do {
                try load(op, args, text: text)
                return true
            } catch { showError(error) }
        }
        if let catalogue { showCatalogue(catalogue) }
        return false
    }

    func importFiles(_ urls: [URL]) {
        for url in urls { change("import", ["path": url.path]) }
    }

    @objc func copyToPro(_ sender: Any?) {
        let title = path.map { URL(fileURLWithPath: $0).deletingPathExtension().lastPathComponent } ?? ""
        app.openPro()?.change("copy", ["name": title], text: source.string)
    }

    @objc func titleEntered(_ sender: Any?) {
        if commitNote() { window?.makeFirstResponder(mode == 2 ? preview : source) }
    }

    @objc func addBook(_ sender: Any?) { bookDialog(0) }
    @objc func addNote(_ sender: Any?) { change("newNote") }

    func bookDialog(_ action: Int) {
        let alert = NSAlert()
        alert.messageText = ["새 노트북", "하위 노트북 추가", "노트북 이름 변경"][action]
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 280, height: 24))
        field.stringValue = action == 2 ? catalogue?.leaf ?? "" : ""
        field.placeholderString = "노트북 이름"
        alert.accessoryView = field
        alert.addButton(withTitle: "확인")
        alert.addButton(withTitle: "취소")
        alert.window.initialFirstResponder = field
        if alert.runModal() == .alertFirstButtonReturn {
            change(action == 2 ? "renameBook" : "newBook", ["name": field.stringValue, "child": action == 1])
        }
    }

    @objc func noteCommand(_ item: NSMenuItem) {
        guard let catalogue else { return }
        switch item.tag {
        case 0...2: bookDialog(item.tag)
        case 3, 7:
            let alert = NSAlert()
            alert.messageText = item.tag == 3 ? "빈 노트북을 삭제하시겠습니까?" : "이 노트를 NoteXX 휴지통으로 옮기시겠습니까?"
            alert.addButton(withTitle: "취소")
            alert.addButton(withTitle: item.tag == 3 ? "삭제" : "이동").hasDestructiveAction = true
            if alert.runModal() == .alertSecondButtonReturn { change(item.tag == 3 ? "removeBook" : "trash") }
        case 4: window?.makeFirstResponder(search)
        case 5: window?.makeFirstResponder(titleField)
        case 6:
            let alert = NSAlert()
            alert.messageText = "노트 이동"
            let popup = NSPopUpButton(frame: NSRect(x: 0, y: 0, width: 280, height: 28))
            popup.addItems(withTitles: catalogue.books)
            popup.selectItem(at: catalogue.book)
            alert.accessoryView = popup
            alert.addButton(withTitle: "이동")
            alert.addButton(withTitle: "취소")
            if alert.runModal() == .alertFirstButtonReturn {
                change("move", ["index": popup.indexOfSelectedItem])
            }
        case 8: NSWorkspace.shared.open(URL(fileURLWithPath: catalogue.folder))
        case 9:
            let trash = app.dataFolder.appendingPathComponent("Trash")
            do {
                try FileManager.default.createDirectory(at: trash, withIntermediateDirectories: true)
                NSWorkspace.shared.open(trash)
            } catch { showError(error) }
        case 10: change("reload")
        default: break
        }
    }
}
