import AppKit
import ImageIO
import UniformTypeIdentifiers

struct ImageLink: Decodable {
    let uri: String
    let file: String
    let width: Int?
    let offset: Int?
    let alt: String
}

private let imageBudget = 16 * 1024 * 1024

private func dimensions(_ source: CGImageSource) -> (Int, Int)? {
    guard let info = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
        let width = info[kCGImagePropertyPixelWidth] as? Int,
        let height = info[kCGImagePropertyPixelHeight] as? Int,
        (1...16384).contains(width), (1...16384).contains(height), width * height <= 32_000_000
    else { return nil }
    return (width, height)
}

extension EditorWindow {
    var imagesFolder: URL { app.dataFolder.appendingPathComponent("Images", isDirectory: true) }

    func pasteImage(from board: NSPasteboard) -> Bool {
        guard pro, path != nil, let type = board.availableType(from: [.png, .tiff]),
            let data = board.data(forType: type)
        else { return false }
        do {
            guard let input = CGImageSourceCreateWithData(data as CFData, nil), dimensions(input) != nil,
                let image = CGImageSourceCreateImageAtIndex(input, 0, nil),
                let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]),
                png.count <= imageBudget
            else { throw EditorError(message: "이미지를 읽을 수 없거나 크기 한도를 초과했습니다.") }
            try FileManager.default.createDirectory(at: imagesFolder, withIntermediateDirectories: true)
            guard try imagesFolder.resourceValues(forKeys: [.isSymbolicLinkKey]).isSymbolicLink != true
            else { throw EditorError(message: "연결된 이미지 폴더에는 저장할 수 없습니다.") }
            let name = UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased() + ".png"
            try png.write(to: imagesFolder.appendingPathComponent(name), options: .withoutOverwriting)
            if mode != 1 {
                mode = 1
                updateMode()
            }
            source.insertText("![이미지](notexx-image:\(name))", replacementRange: source.selectedRange())
        } catch { showError(error) }
        return true
    }

    func resizeImage(_ link: ImageLink, width: Int?) {
        guard let offset = link.offset else { return }
        let text = source.string as NSString
        let range = NSRange(location: offset, length: link.uri.utf16.count)
        guard NSMaxRange(range) <= text.length, text.substring(with: range) == link.uri else {
            render()
            return
        }
        let base = "notexx-image:" + link.file
        let replacement = width.map { base + "#width=\(min(16384,max(1,$0)))" } ?? base
        guard replacement != link.uri else { return }
        source.insertText(replacement, replacementRange: range)
        renderTimer?.invalidate()
        render()
    }

    func windowDidResize(_ notification: Notification) { scheduleRender() }
}

final class PreviewView: NSTextView {
    weak var owner: EditorWindow?
    private struct Picture {
        let link: ImageLink
        let location: Int
        let size: NSSize
        let file: URL
    }
    private var pictures: [Picture] = []
    private var drag: (picture: Picture, frame: NSRect)?
    private var context: Picture?
    private var availableWidth: CGFloat { max(1, bounds.width - 2 * textContainerInset.width - 12) }

    private func attachment(_ file: URL, _ link: ImageLink, budget: inout Int) -> NSTextAttachment? {
        guard budget > 0,
            let info = try? file.resourceValues(forKeys: [
                .fileSizeKey, .isRegularFileKey, .isSymbolicLinkKey,
            ]),
            info.isRegularFile == true, info.isSymbolicLink != true,
            let bytes = info.fileSize, bytes <= budget,
            let input = CGImageSourceCreateWithURL(file as CFURL, nil),
            CGImageSourceGetType(input) as String? == UTType.png.identifier,
            let (w, h) = dimensions(input)
        else { return nil }
        budget -= bytes
        let ratio = CGFloat(h) / CGFloat(w)
        let width = min(availableWidth, CGFloat(link.width ?? w), 900 / ratio)
        let size = NSSize(width: width, height: width * ratio)
        let maximum = min(1600, Int(max(size.width, size.height) * 2) + 1)
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceThumbnailMaxPixelSize: maximum,
        ]
        guard let image = CGImageSourceCreateThumbnailAtIndex(input, 0, options as CFDictionary) else {
            return nil
        }
        budget -= image.bytesPerRow * image.height
        let attachment = NSTextAttachment()
        let cell = NSTextAttachmentCell(imageCell: NSImage(cgImage: image, size: size))
        attachment.attachmentCell = cell
        attachment.bounds = NSRect(origin: .zero, size: size)
        return attachment
    }

    func insertImages(_ links: [ImageLink], in rich: NSMutableAttributedString) {
        pictures.removeAll()
        drag = nil
        guard !links.isEmpty, let folder = owner?.imagesFolder else { return }
        let safe = (try? folder.resourceValues(forKeys: [.isSymbolicLinkKey]).isSymbolicLink) == false
        var budget = imageBudget
        var cursor = 0
        for (index, link) in links.enumerated() {
            let token = "\u{e000}\(index)\u{e001}"
            let range = rich.mutableString.range(
                of: token, options: [], range: NSRange(location: cursor, length: rich.length - cursor))
            guard range.location != NSNotFound else { break }
            let file = folder.appendingPathComponent(link.file)
            if safe, let item = attachment(file, link, budget: &budget) {
                pictures.append(
                    Picture(link: link, location: range.location, size: item.bounds.size, file: file))
                rich.replaceCharacters(in: range, with: NSAttributedString(attachment: item))
                cursor = range.location + 1
            } else {
                let fallback = "[\(link.alt)]"
                rich.replaceCharacters(in: range, with: fallback)
                cursor = range.location + fallback.utf16.count
            }
        }
    }

    private func frame(of picture: Picture) -> NSRect {
        guard let layoutManager, picture.location < (textStorage?.length ?? 0) else { return .zero }
        let glyph = layoutManager.glyphIndexForCharacter(at: picture.location)
        let line = layoutManager.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil)
        let baseline = layoutManager.location(forGlyphAt: glyph)
        return NSRect(
            x: textContainerOrigin.x + line.minX + baseline.x,
            y: textContainerOrigin.y + line.minY + baseline.y - picture.size.height,
            width: picture.size.width, height: picture.size.height)
    }

    private func handle(_ frame: NSRect) -> NSRect {
        NSRect(x: frame.maxX - 11, y: frame.maxY - 11, width: 14, height: 14)
    }

    override func draw(_ dirtyRect: NSRect) {
        super.draw(dirtyRect)
        drawTaskMarkers(in: dirtyRect)
        for picture in pictures where picture.link.offset != nil {
            var rect = frame(of: picture)
            if let drag, drag.picture.location == picture.location {
                rect = drag.frame
                NSColor.controlAccentColor.setStroke()
                NSBezierPath(rect: rect).stroke()
            }
            let knob = NSBezierPath(roundedRect: handle(rect).insetBy(dx: 2, dy: 2), xRadius: 3, yRadius: 3)
            NSColor.controlAccentColor.setFill()
            knob.fill()
            NSColor.white.setStroke()
            knob.stroke()
        }
    }

    override func mouseDown(with event: NSEvent) {
        let point = convert(event.locationInWindow, from: nil)
        for picture in pictures where picture.link.offset != nil {
            let rect = frame(of: picture)
            if handle(rect).contains(point) {
                drag = (picture, rect)
                return
            }
        }
        super.mouseDown(with: event)
    }

    override func mouseDragged(with event: NSEvent) {
        guard var current = drag else {
            super.mouseDragged(with: event)
            return
        }
        let point = convert(event.locationInWindow, from: nil)
        let width = min(availableWidth, max(16, point.x - current.frame.minX))
        let ratio = current.picture.size.height / current.picture.size.width
        current.frame.size = NSSize(width: width, height: width * ratio)
        drag = current
        needsDisplay = true
    }

    override func mouseUp(with event: NSEvent) {
        guard let current = drag else {
            super.mouseUp(with: event)
            return
        }
        drag = nil
        needsDisplay = true
        if current.picture.size != current.frame.size {
            owner?.resizeImage(current.picture.link, width: Int(current.frame.width.rounded()))
        }
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        let point = convert(event.locationInWindow, from: nil)
        guard let picture = pictures.first(where: { frame(of: $0).contains(point) }) else {
            return super.menu(for: event)
        }
        context = picture
        let menu = NSMenu()
        if picture.link.offset != nil {
            menu.item("너비 지정…", #selector(imageAction), tag: 0, target: self)
            menu.item("원래 크기로", #selector(imageAction), tag: 1, target: self)
            menu.separator()
        }
        menu.item("원본 이미지 복사", #selector(imageAction), tag: 2, target: self)
        menu.item("Finder에서 보기", #selector(imageAction), tag: 3, target: self)
        return menu
    }

    @objc private func imageAction(_ sender: NSMenuItem) {
        guard let item = context else { return }
        switch sender.tag {
        case 0:
            let panel = NSAlert()
            panel.messageText = "이미지 너비 (px)"
            let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 190, height: 24))
            field.stringValue = String(item.link.width ?? Int(item.size.width))
            panel.accessoryView = field
            panel.window.initialFirstResponder = field
            panel.addButton(withTitle: "적용")
            panel.addButton(withTitle: "취소")
            if panel.runModal() == .alertFirstButtonReturn {
                guard let value = Int(field.stringValue), (1...16384).contains(value) else {
                    showError(EditorError(message: "1~16384 사이의 숫자를 입력해 주세요."))
                    return
                }
                owner?.resizeImage(item.link, width: value)
            }
        case 1: owner?.resizeImage(item.link, width: nil)
        case 2:
            if let image = NSImage(contentsOf: item.file) {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.writeObjects([image])
            }
        default: NSWorkspace.shared.activateFileViewerSelecting([item.file])
        }
    }
}
