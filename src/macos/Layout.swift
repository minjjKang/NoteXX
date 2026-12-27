import AppKit

extension NSView {
    func fill(_ parent: NSView, inset: CGFloat = 0) {
        translatesAutoresizingMaskIntoConstraints = false
        parent.addSubview(self)
        NSLayoutConstraint.activate([
            leadingAnchor.constraint(equalTo: parent.leadingAnchor, constant: inset),
            trailingAnchor.constraint(equalTo: parent.trailingAnchor, constant: -inset),
            topAnchor.constraint(equalTo: parent.topAnchor, constant: inset),
            bottomAnchor.constraint(equalTo: parent.bottomAnchor, constant: -inset),
        ])
    }
}

private func stack(_ views: [NSView], vertical: Bool = false, padding: CGFloat = 0) -> NSStackView {
    let s = NSStackView(views: views)
    s.orientation = vertical ? .vertical : .horizontal
    s.alignment = vertical ? .width : .centerY
    s.distribution = .fill
    s.spacing = vertical ? 0 : 10
    s.edgeInsets = NSEdgeInsets(top: padding / 2, left: padding, bottom: padding / 2, right: padding)
    return s
}

private func divider(vertical: Bool = false) -> NSBox {
    let line = NSBox()
    line.boxType = .separator
    if vertical {
        line.widthAnchor.constraint(equalToConstant: 1).isActive = true
    } else {
        line.heightAnchor.constraint(equalToConstant: 1).isActive = true
    }
    return line
}

extension EditorWindow {
    func buildLayout() {
        for (text, scroll) in [(source, sourceScroll), (preview, previewScroll)] {
            scroll.hasVerticalScroller = true
            scroll.autohidesScrollers = true
            scroll.drawsBackground = true
            text.frame = NSRect(x: 0, y: 0, width: 400, height: 400)
            text.minSize = .zero
            text.maxSize = NSSize(
                width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
            text.textContainerInset = NSSize(width: 18, height: 18)
            text.isVerticallyResizable = true
            text.autoresizingMask = [.width]
            text.textContainer?.widthTracksTextView = true
            text.usesFindBar = true
            text.isAutomaticQuoteSubstitutionEnabled = false
            text.isAutomaticDashSubstitutionEnabled = false
            text.isAutomaticTextReplacementEnabled = false
            text.isAutomaticSpellingCorrectionEnabled = false
            scroll.documentView = text
        }
        source.isRichText = false
        source.allowsUndo = true
        source.registerForDraggedTypes([.fileURL])
        preview.isEditable = false
        preview.isRichText = true
        preview.isHorizontallyResizable = false
        panes.orientation = .horizontal
        panes.alignment = .height
        panes.distribution = .fillEqually
        panes.spacing = 1
        panes.addArrangedSubview(sourceScroll)
        if pro { panes.addArrangedSubview(previewScroll) }
        let area = NSView()
        panes.fill(area)
        if pro {
            empty.target = app
            empty.action = #selector(App.newDocument)
            empty.bezelStyle = .rounded
            empty.translatesAutoresizingMaskIntoConstraints = false
            area.addSubview(empty)
            empty.centerXAnchor.constraint(equalTo: area.centerXAnchor).isActive = true
            empty.centerYAnchor.constraint(equalTo: area.centerYAnchor).isActive = true
            titleField.placeholderString = "노트 제목"
            titleField.font = .systemFont(ofSize: 19, weight: .semibold)
            titleField.isBordered = false
            titleField.drawsBackground = false
            titleField.target = self
            titleField.action = #selector(titleEntered)
            titleField.cell?.sendsActionOnEndEditing = false
        }
        modes.target = self
        modes.action = #selector(modeChanged)
        modes.selectedSegment = 0
        encoding.addItems(withTitles: ["UTF-8", "UTF-8 BOM", "UTF-16 LE", "UTF-16 BE", "한국어 (CP949)"])
        eol.addItems(withTitles: ["CRLF", "LF", "CR"])
        eol.selectItem(withTitle: "LF")
        for button in [encoding, eol] {
            button.controlSize = .small
            button.isBordered = false
            button.font = .systemFont(ofSize: 12)
            button.target = self
            button.action = #selector(changeFormat)
            button.autoenablesItems = false
        }
        encoding.setAccessibilityLabel("인코딩")
        eol.setAccessibilityLabel("줄 끝")
        for field in [position, status] {
            field.font = .monospacedDigitSystemFont(ofSize: 12, weight: .regular)
            field.textColor = .secondaryLabelColor
        }
        let footer = stack([position, NSView(), status, encoding, eol], padding: 10)
        let content = pro ? stack([stack([titleField], padding: 16), divider(), area], vertical: true) : area
        let main = pro ? stack([sidebar(), divider(vertical: true), content]) : content
        (main as? NSStackView)?.spacing = 0
        if pro { content.trailingAnchor.constraint(equalTo: main.trailingAnchor).isActive = true }
        let root = stack([main, divider(), footer], vertical: true)
        root.fill(window!.contentView!)
        main.widthAnchor.constraint(equalTo: root.widthAnchor).isActive = true
        if pro { area.widthAnchor.constraint(equalTo: content.widthAnchor).isActive = true }
        let toolbar = NSToolbar(identifier: pro ? "Pro" : "Light")
        toolbar.delegate = self
        toolbar.displayMode = .iconOnly
        window?.toolbarStyle = .unified
        window?.toolbar = toolbar
        window?.contentView?.layoutSubtreeIfNeeded()
        updateMode()
    }

    func sidebar() -> NSView {
        func section(_ text: String, _ table: NSTableView, _ action: Selector, _ tip: String) -> NSView {
            let label = NSTextField(labelWithString: text)
            label.font = .systemFont(ofSize: 12, weight: .semibold)
            label.textColor = .secondaryLabelColor
            let add = NSButton(
                image: NSImage(systemSymbolName: "plus", accessibilityDescription: tip)!, target: self,
                action: action)
            add.isBordered = false
            add.toolTip = tip
            let header = stack([label, NSView(), add], padding: 12)
            let column = NSTableColumn(identifier: .init(text))
            column.resizingMask = .autoresizingMask
            table.addTableColumn(column)
            table.headerView = nil
            table.style = .sourceList
            table.rowHeight = 30
            table.backgroundColor = .clear
            table.columnAutoresizingStyle = .uniformColumnAutoresizingStyle
            table.delegate = self
            table.dataSource = self
            table.setAccessibilityLabel(text)
            let scroll = NSScrollView()
            scroll.hasVerticalScroller = true
            scroll.drawsBackground = false
            scroll.documentView = table
            return stack([header, scroll], vertical: true)
        }
        let sidebar = NSVisualEffectView()
        sidebar.material = .sidebar
        sidebar.widthAnchor.constraint(equalToConstant: 224).isActive = true
        search.placeholderString = "제목 및 본문 검색"
        search.delegate = self
        let top = section("노트북", books, #selector(addBook), "새 노트북")
        let bottom = section("노트", notes, #selector(addNote), "새 노트")
        let side = stack([stack([search], padding: 12), top, divider(), bottom], vertical: true)
        side.fill(sidebar)
        top.heightAnchor.constraint(equalTo: side.heightAnchor, multiplier: 0.32).isActive = true
        return sidebar
    }
}

extension EditorWindow: NSToolbarDelegate {
    func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        toolbarDefaultItemIdentifiers(toolbar)
    }

    func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        var ids: [NSToolbarItem.Identifier] = [.init("new"), .init("open"), .init("save"), .flexibleSpace]
        if pro { ids.append(.init("view")) }
        return ids + [.init("find"), .init("switch")]
    }

    func toolbar(
        _ toolbar: NSToolbar, itemForItemIdentifier id: NSToolbarItem.Identifier,
        willBeInsertedIntoToolbar flag: Bool
    ) -> NSToolbarItem? {
        let item = NSToolbarItem(itemIdentifier: id)
        func configure(_ label: String, _ icon: String, _ action: Selector, _ target: AnyObject?) {
            item.label = label
            item.toolTip = label
            item.image = NSImage(systemSymbolName: icon, accessibilityDescription: label)
            item.action = action
            item.target = target
        }
        switch id.rawValue {
        case "new":
            configure(
                pro ? "새 노트" : "새 탭", "square.and.pencil",
                pro ? #selector(App.newDocument) : #selector(App.newTab), app)
        case "open": configure(pro ? "가져오기" : "열기", "folder", #selector(App.openDocument), app)
        case "save": configure("저장", "square.and.arrow.down", #selector(saveDocument), self)
        case "view":
            item.view = modes
            item.label = "Markdown 보기"
        case "find": configure("찾기", "magnifyingglass", #selector(findText), self)
        case "switch":
            let button = NSButton(
                title: pro ? "Light" : "Pro",
                image: NSImage(
                    systemSymbolName: pro ? "doc.text" : "books.vertical", accessibilityDescription: nil)!,
                target: app, action: #selector(App.switchMode))
            button.bezelStyle = .texturedRounded
            button.imagePosition = .imageLeading
            item.label = button.title + " 열기"
            item.view = button
        default: return nil
        }
        return item
    }

    @objc func findText(_ sender: Any?) {
        let action = NSMenuItem()
        action.tag = Int(NSTextFinder.Action.showFindInterface.rawValue)
        let view = mode == 2 ? preview : source
        window?.makeFirstResponder(view)
        view.performTextFinderAction(action)
    }
}
