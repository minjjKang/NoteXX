import AppKit

final class SourceView: NSTextView {
    weak var owner: EditorWindow?

    @objc func insertDateTime(_ sender: Any?) {
        guard isEditable, let owner else { return }
        do {
            let text = try owner.core.dateText(DateFormatSettings.pattern)
            insertText(text, replacementRange: selectedRange())
        } catch {
            showError(error)
        }
    }

    override func paste(_ sender: Any?) {
        if owner?.pasteImage(from: .general) == true { return }
        super.paste(sender)
    }

    override func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        if menuItem.action == #selector(insertDateTime(_:)) { return isEditable }
        if menuItem.action == #selector(paste(_:)), owner?.pro == true, owner?.path != nil,
            NSPasteboard.general.availableType(from: [.png, .tiff]) != nil
        {
            return true
        }
        return super.validateMenuItem(menuItem)
    }

    override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
        if sender.draggingPasteboard.types?.contains(.fileURL) == true { return .copy }
        return super.draggingEntered(sender)
    }

    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        if let owner,
            let urls = sender.draggingPasteboard.readObjects(
                forClasses: [NSURL.self],
                options: [.urlReadingFileURLsOnly: true]) as? [URL], !urls.isEmpty
        {
            if owner.pro { owner.importFiles(urls) } else { owner.app.openFiles(urls) }
            return true
        }
        return super.performDragOperation(sender)
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        owner?.scheduleRender()
    }
}

extension PreviewView {
    // Keep the underlying text and link for copying and hit testing.
    func drawTaskMarkers(in dirtyRect: NSRect) {
        guard let layoutManager, let textContainer, let textStorage else { return }
        let origin = textContainerOrigin
        let glyphs = layoutManager.glyphRange(
            forBoundingRect: dirtyRect.offsetBy(dx: -origin.x, dy: -origin.y), in: textContainer)
        let characters = layoutManager.characterRange(forGlyphRange: glyphs, actualGlyphRange: nil)
        let emptyBox = NSImage(systemSymbolName: "square", accessibilityDescription: nil)?
            .withSymbolConfiguration(.init(paletteColors: [.secondaryLabelColor]))
        let filledBox = NSImage(systemSymbolName: "checkmark.square.fill", accessibilityDescription: nil)?
            .withSymbolConfiguration(.init(paletteColors: [.white, .controlAccentColor]))
        textStorage.enumerateAttribute(.link, in: characters) { link, range, _ in
            guard link is NSNumber,
                let font = textStorage.attribute(.font, at: range.location, effectiveRange: nil) as? NSFont
            else { return }
            let checked = textStorage.mutableString.character(at: range.location) == 0x2611
            let symbol = checked ? filledBox : emptyBox
            let glyph = layoutManager.glyphIndexForCharacter(at: range.location)
            let line = layoutManager.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil)
            let baseline = layoutManager.location(forGlyphAt: glyph)
            let side = font.pointSize
            let rect = NSRect(
                x: origin.x + line.minX + baseline.x,
                y: origin.y + line.minY + baseline.y - (side + font.capHeight) / 2 - side * 0.1,
                width: side * 1.1, height: side)
            symbol?.draw(in: rect, from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true,
                hints: nil)
        }
    }
}

extension EditorWindow {
    @objc func modeChanged(_ sender: NSSegmentedControl) {
        mode = sender.selectedSegment
        updateMode()
    }

    @objc func setMode(_ sender: NSMenuItem) {
        mode = sender.tag
        updateMode()
    }

    func updateMode() {
        guard pro else {
            mode = 0
            window?.makeFirstResponder(source)
            return
        }
        let noNote = pro && path == nil
        modes.selectedSegment = mode
        panes.isHidden = noNote
        sourceScroll.isHidden = mode == 2
        previewScroll.isHidden = mode == 0
        window?.contentView?.layoutSubtreeIfNeeded()
        if noNote {
            window?.makeFirstResponder(empty)
            return
        }
        window?.makeFirstResponder(mode == 2 ? preview : source)
        render()
    }

    func scheduleRender() {
        renderTimer?.invalidate()
        guard pro, mode != 0 else { return }
        renderTimer = Timer.scheduledTimer(withTimeInterval: 0.16, repeats: false) { [weak self] _ in
            self?.render()
        }
    }

    func render() {
        guard pro, mode != 0, !panes.isHidden else { return }
        let dark = source.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        let font = source.font ?? .monospacedSystemFont(ofSize: 15, weight: .regular)
        do {
            let traits = NSFontManager.shared.traits(of: font)
            let style = (traits.contains(.boldFontMask) ? 1 : 0) + (traits.contains(.italicFontMask) ? 2 : 0)
            let rendered: Preview = try core.call(
                "render",
                [
                    "width": Int(max(120, previewScroll.bounds.width - 48) * 20),
                    "dark": dark, "style": style, "size": Int(font.pointSize),
                    "family": font.familyName ?? "Menlo",
                ], text: source.string)
            let rich = try NSMutableAttributedString(
                data: Data(rendered.rtf.utf8), options: [.documentType: NSAttributedString.DocumentType.rtf],
                documentAttributes: nil)
            // Map the renderer's paragraph indices to the checkboxes in AppKit's RTF text.
            let string = rich.string as NSString
            var line = 0
            var offset = 0
            for task in rendered.tasks {
                while line < task.line && offset < string.length {
                    offset = NSMaxRange(string.paragraphRange(for: NSRange(location: offset, length: 0)))
                    line += 1
                }
                guard offset < string.length else { break }
                let range = string.paragraphRange(for: NSRange(location: offset, length: 0))
                let marker = string.range(of: task.checked ? "☑" : "☐", options: [], range: range)
                if marker.location != NSNotFound {
                    rich.addAttributes(
                        [.link: NSNumber(value: task.offset), .foregroundColor: NSColor.clear,
                         .font: NSFont.systemFont(ofSize: font.pointSize)], range: marker)
                }
            }
            preview.insertImages(rendered.images, in: rich)
            preview.textStorage?.setAttributedString(rich)
        } catch { preview.string = error.localizedDescription }
    }

    func textView(_ textView: NSTextView, clickedOnLink link: Any, at charIndex: Int) -> Bool {
        guard let offset = (link as? NSNumber)?.intValue else { return true }
        let text = source.string as NSString
        guard offset > 0, offset + 1 < text.length else { return true }
        let marker = text.substring(with: NSRange(location: offset - 1, length: 3))
        if ["[ ]", "[x]", "[X]"].contains(marker) {
            source.insertText(
                marker == "[ ]" ? "x" : " ", replacementRange: NSRange(location: offset, length: 1))
        }
        return true
    }

    @objc func mark(_ item: NSMenuItem) {
        guard pro, path != nil else { return }
        let text = source.string as NSString
        var range = source.selectedRange()
        if item.tag < 3 || item.tag >= 8 {
            range = text.lineRange(for: range)
            if range.length > 0 && text.character(at: NSMaxRange(range) - 1) == 10 { range.length -= 1 }
        }
        do {
            let result: Replacement = try core.call(
                "mark", ["index": item.tag], text: text.substring(with: range))
            window?.makeFirstResponder(source)
            source.insertText(result.text, replacementRange: range)
            source.setSelectedRange(
                NSRange(location: range.location + result.start, length: result.end - result.start))
        } catch { showError(error) }
    }

    func applyPreferences() {
        let settings = UserDefaults.standard
        let size = CGFloat(settings.integer(forKey: "fontSize"))
        let points = size > 0 ? size : 15
        source.font =
            NSFont(name: settings.string(forKey: "fontName") ?? "Menlo", size: points)
            ?? NSFont.monospacedSystemFont(ofSize: points, weight: .regular)
        source.isHorizontallyResizable = !wrap
        sourceScroll.hasHorizontalScroller = !wrap
        source.textContainer?.widthTracksTextView = wrap
        if !wrap {
            source.textContainer?.containerSize = NSSize(
                width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        } else {
            source.setFrameSize(NSSize(width: sourceScroll.contentSize.width, height: source.frame.height))
        }
        scheduleRender()
    }

    @objc func toggleWrap(_ sender: Any?) {
        UserDefaults.standard.set(wrap, forKey: "noWrap")
        app.editors.forEach { $0.applyPreferences() }
    }

    @objc func chooseFont(_ sender: Any?) {
        let manager = NSFontManager.shared
        manager.target = self
        if let font = source.font { manager.setSelectedFont(font, isMultiple: false) }
        manager.orderFrontFontPanel(sender)
    }

    @objc func changeFont(_ sender: NSFontManager) {
        guard let current = source.font else { return }
        let font = sender.convert(current)
        UserDefaults.standard.set(font.fontName, forKey: "fontName")
        setSize(Int(font.pointSize))
    }

    @objc func zoomText(_ sender: NSMenuItem) {
        let current = Int(source.font?.pointSize ?? 15)
        setSize(sender.tag == 0 ? 15 : current + sender.tag)
    }

    private func setSize(_ points: Int) {
        UserDefaults.standard.set(min(72, max(8, points)), forKey: "fontSize")
        app.editors.forEach { $0.applyPreferences() }
    }
}
