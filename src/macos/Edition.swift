import AppKit

enum Edition: String {
    case light = "com.github.minjjKang.NoteXX"
    case pro = "com.github.minjjKang.NoteXX.Pro"

    var other: Self { self == .light ? .pro : .light }
    var title: String { self == .light ? "NoteXX Light" : "NoteXX Pro" }
    var filename: String { self == .light ? "NoteXX.app" : "NoteXX Pro.app" }

    func application(beside current: URL) throws -> URL {
        let url = current.deletingLastPathComponent().appendingPathComponent(filename, isDirectory: true)
        guard Bundle(url: url)?.bundleIdentifier == rawValue else {
            throw EditorError(message: "\(title) 앱을 찾을 수 없습니다. 두 앱을 같은 폴더에 설치해 주세요.")
        }
        return url
    }

    func launch(files: [URL] = [], copy: NoteCopy? = nil, then finish: (() -> Void)? = nil) {
        do {
            let target = try application(beside: Bundle.main.bundleURL)
            let config = NSWorkspace.OpenConfiguration()
            let transfer = try copy?.write()
            if transfer != nil { config.addsToRecentItems = false }
            let completion: (NSRunningApplication?, Error?) -> Void = { _, error in
                if let error {
                    if let transfer { try? FileManager.default.removeItem(at: transfer) }
                    showError(error)
                }
                finish?()
            }
            if files.isEmpty && transfer == nil {
                NSWorkspace.shared.openApplication(
                    at: target, configuration: config, completionHandler: completion)
            } else {
                NSWorkspace.shared.open(
                    transfer.map { [$0] } ?? files, withApplicationAt: target,
                    configuration: config, completionHandler: completion)
            }
        } catch {
            showError(error)
            finish?()
        }
    }
}

// Send unsaved text to the running notebook without using the system clipboard
// or putting the text in process arguments. Only the receiving app edits the library.
struct NoteCopy: Codable {
    let title: String
    let text: String
    static let directory = FileManager.default.temporaryDirectory.appendingPathComponent(
        "NoteXX-Copies", isDirectory: true)

    func write() throws -> URL {
        try FileManager.default.createDirectory(
            at: Self.directory, withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700])
        let url = Self.directory.appendingPathComponent(UUID().uuidString).appendingPathExtension(
            "notexx-copy")
        try PropertyListEncoder().encode(self).write(to: url, options: .withoutOverwriting)
        return url
    }

    static func read(_ url: URL) throws -> Self? {
        guard url.pathExtension == "notexx-copy",
            UUID(uuidString: url.deletingPathExtension().lastPathComponent) != nil,
            url.deletingLastPathComponent().resolvingSymlinksInPath().path
                == directory.resolvingSymlinksInPath().path
        else { return nil }
        let data = try Data(contentsOf: url)
        let note = try PropertyListDecoder().decode(Self.self, from: data)
        try FileManager.default.removeItem(at: url)
        return note
    }
}
