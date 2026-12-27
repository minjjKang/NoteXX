import AppKit

// Keep all three views mounted when changing the layout, including the active
// field editor, the selected notebook and the scroll position of each list.
final class ProNavigationView: NSView {
    private weak var owner: EditorWindow?
    private let core: Core
    private let books = NSVisualEffectView()
    private let notes = NSVisualEffectView()
    private let bookList: NSStackView
    private let noteList: NSStackView
    private let search: NSView
    private let content = NSView()
    private let first = PaneDivider()
    private let second = PaneDivider()

    override var isFlipped: Bool { true }
    var sizes: PaneSizes { core.navigation(in: bounds.size) }

    init(owner: EditorWindow, books: NSStackView, notes: NSStackView, search: NSView, content: NSView) {
        self.owner = owner
        core = owner.core
        bookList = books
        noteList = notes
        self.search = search
        super.init(frame: .zero)
        for pane in [self.books, self.notes] {
            pane.material = .sidebar
            addSubview(pane)
        }
        addSubview(self.content)
        books.fill(self.books)
        notes.fill(self.notes)
        search.heightAnchor.constraint(equalToConstant: 40).isActive = true
        content.fill(self.content)
        for divider in [first, second] {
            addSubview(divider)
            divider.setAccessibilityLabel(divider === first ? "노트북 목록 크기" : "노트 목록 너비")
        }
    }

    required init?(coder: NSCoder) { return nil }

    func updateArrangement() {
        // The compact layout keeps search above both lists, as in the original sidebar.
        let stacked = sizes.stacked
        let target = stacked ? bookList : noteList
        if search.superview !== target {
            let field = owner?.search
            let focused = field?.currentEditor() != nil
            search.removeFromSuperview()
            target.insertArrangedSubview(search, at: stacked ? 0 : 1)
            if focused { window?.makeFirstResponder(field) }
        }
        needsLayout = true
        layoutSubtreeIfNeeded()
    }

    override func layout() {
        super.layout()
        let size = sizes
        let bw = CGFloat(size.books)
        let nw = CGFloat(size.notes)
        let edge = size.stacked ? bw : bw + nw
        let height = bounds.height
        let split = CGFloat(size.height)
        let x = size.stacked ? 0 : bw
        let top = size.stacked ? split : 0
        books.frame = NSRect(x: 0, y: 0, width: bw, height: split)
        notes.frame = NSRect(x: x, y: top, width: nw, height: max(0, height - top))
        content.frame = NSRect(x: edge, y: 0, width: max(0, bounds.width - edge), height: height)
        first.horizontal = size.stacked
        first.frame =
            size.stacked
            ? NSRect(x: 0, y: split - 4, width: bw, height: 8)
            : NSRect(x: bw - 4, y: 0, width: 8, height: height)
        second.frame = NSRect(x: edge - 4, y: 0, width: 8, height: height)
    }

    fileprivate func move(_ divider: PaneDivider, to position: CGFloat) {
        core.resizeNavigation(in: bounds.size, first: divider === first, position: position)
        needsLayout = true
        layoutSubtreeIfNeeded()
        owner?.scheduleRender()
    }

    fileprivate func finishResize() { owner?.rememberLayout() }
}

private final class PaneDivider: NSView {
    var horizontal = false {
        didSet {
            if oldValue != horizontal {
                window?.invalidateCursorRects(for: self)
                needsDisplay = true
            }
        }
    }
    private var offset: CGFloat = 0

    override func resetCursorRects() {
        addCursorRect(bounds, cursor: horizontal ? .resizeUpDown : .resizeLeftRight)
    }

    override func draw(_ dirtyRect: NSRect) {
        NSColor.separatorColor.setFill()
        let line =
            horizontal
            ? NSRect(x: 0, y: bounds.midY, width: bounds.width, height: 1)
            : NSRect(x: bounds.midX, y: 0, width: 1, height: bounds.height)
        line.fill()
    }

    private func position(_ event: NSEvent) -> CGFloat {
        let pt = superview?.convert(event.locationInWindow, from: nil) ?? .zero
        return horizontal ? pt.y : pt.x
    }

    override func mouseDown(with event: NSEvent) {
        offset = position(event) - (horizontal ? frame.midY : frame.midX)
    }

    override func mouseDragged(with event: NSEvent) {
        (superview as? ProNavigationView)?.move(self, to: position(event) - offset)
    }

    override func mouseUp(with event: NSEvent) {
        (superview as? ProNavigationView)?.finishResize()
    }
}
