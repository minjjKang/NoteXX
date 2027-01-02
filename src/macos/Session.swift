import AppKit
import CryptoKit
import Darwin

// Saved tabs are reopened from disk. Only dirty tabs include the edit buffer and
// the Rust format/stamp needed to guard the next save against external changes.
struct LightTab: Codable {
    struct Draft: Codable {
        let metadata: String
        let text: String
    }
    let path: String?
    let draft: Draft?
    let selection: NSRange
    let scroll: CGFloat
    let selected: Bool

    init(_ editor: EditorWindow) throws {
        path = editor.path
        if editor.dirty {
            struct Snapshot: Decodable { let metadata: String }
            let state: Snapshot = try editor.core.call("snapshot")
            draft = Draft(metadata: state.metadata, text: editor.source.string)
        } else {
            draft = nil
        }
        selection = editor.source.selectedRange()
        scroll = editor.sourceScroll.contentView.bounds.minY
        selected = editor.window?.tabGroup?.selectedWindow === editor.window
    }

    func restore(in editor: EditorWindow) throws {
        if let draft {
            try editor.load("restore", ["metadata": draft.metadata])
            editor.source.string = draft.text
            editor.dirty = !editor.isBlank
            if editor.dirty { editor.status.stringValue = "초안 복원됨" }
        } else if let path {
            try editor.load("load", ["path": path])
        }
        let count = editor.source.string.utf16.count
        let start = min(selection.location, count)
        editor.source.setSelectedRange(NSRange(location: start, length: min(selection.length, count - start)))
        editor.source.scroll(NSPoint(x: 0, y: scroll))
        editor.updatePosition()
    }
}

// Each archive gets its own protected directory and key, so removing or
// recovering Light tabs cannot remove the user's desktop notes.
class EncryptedArchive<Record: Codable> {
    let folder: URL
    let file: URL
    var keyFile: URL { folder.appendingPathComponent("session.key") }

    init(directory: URL) {
        folder = directory
        file = directory.appendingPathComponent("session.dat")
    }

    fileprivate func checkFolder() throws {
        var info = stat()
        guard lstat(folder.path, &info) == 0, info.st_mode & S_IFMT == S_IFDIR,
            info.st_uid == geteuid(), info.st_mode & 0o077 == 0
        else { throw EditorError(message: "복구 폴더의 소유자와 접근 권한을 확인해 주세요.") }
    }

    private func sessionKey(create: Bool) throws -> SymmetricKey {
        try checkFolder()
        let path = keyFile.path
        let error = EditorError(message: "세션 복구 키 파일을 확인해 주세요.")
        if create && !FileManager.default.fileExists(atPath: file.path) {
            // Set permissions at creation. Never truncate or replace an existing key.
            let fd = Darwin.open(path, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC | O_NOFOLLOW, 0o600)
            if fd >= 0 {
                let handle = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
                let key = SymmetricKey(size: .bits256)
                do {
                    try handle.write(contentsOf: key.withUnsafeBytes { Data($0) })
                    try handle.synchronize()
                    try handle.close()
                    return key
                } catch {
                    try? FileManager.default.removeItem(at: keyFile)
                    throw error
                }
            }
            guard errno == EEXIST else { throw error }
        }
        let fd = Darwin.open(path, O_RDONLY | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK)
        guard fd >= 0 else { throw error }
        let handle = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        defer { try? handle.close() }
        var info = stat()
        guard fstat(fd, &info) == 0, info.st_mode & S_IFMT == S_IFREG,
            info.st_uid == geteuid(), info.st_mode & 0o077 == 0, info.st_size == 32,
            let data = try handle.read(upToCount: 33), data.count == 32
        else { throw error }
        return SymmetricKey(data: data)
    }

    func read() throws -> [Record] {
        guard FileManager.default.fileExists(atPath: file.path) else { return [] }
        return try Self.decode(file, using: sessionKey(create: false))
    }

    static func decode(_ file: URL, using key: SymmetricKey) throws -> [Record] {
        let data = try Data(contentsOf: file)
        let box = try AES.GCM.SealedBox(combined: data)
        let plain = try AES.GCM.open(box, using: key)
        return try PropertyListDecoder().decode([Record].self, from: plain)
    }

    func store(_ groups: [Record]) throws {
        try FileManager.default.createDirectory(
            at: folder, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        let data = try PropertyListEncoder().encode(groups)
        let encrypted = try AES.GCM.seal(data, using: sessionKey(create: true))
        guard let bytes = encrypted.combined else { throw EditorError(message: "세션을 암호화할 수 없습니다.") }
        try bytes.write(to: file, options: .atomic)
    }
}

final class LightSession: EncryptedArchive<[LightTab]> {
    var timer: Timer?
    var restoring = false
    var blockWrites = false
    let legacyFile: URL

    init(folder root: URL) {
        legacyFile = root.appendingPathComponent("session.dat")
        super.init(directory: root.appendingPathComponent("Recovery", isDirectory: true))
    }

    func write(_ editors: [EditorWindow]) throws {
        timer?.invalidate()
        timer = nil
        guard !blockWrites else { throw EditorError(message: "기존 복구본을 보관할 수 없습니다. 작업을 파일로 저장해 주세요.") }
        let windows = editors.filter { !$0.pro }
        let fm = FileManager.default
        if windows.isEmpty || (windows.count == 1 && windows[0].isBlank) {
            if fm.fileExists(atPath: file.path) {
                try checkFolder()
                try fm.removeItem(at: file)
            }
            return
        }

        var groups = [[LightTab]]()
        var seen = Set<ObjectIdentifier>()
        for editor in windows {
            guard let window = editor.window, !seen.contains(ObjectIdentifier(window)) else { continue }
            let tabs = (window.tabbedWindows ?? [window]).compactMap { tab -> EditorWindow? in
                guard let item = tab.windowController as? EditorWindow, windows.contains(item),
                    seen.insert(ObjectIdentifier(tab)).inserted
                else { return nil }
                return item
            }
            let group = try tabs.map(LightTab.init)
            if tabs.contains(where: { $0.window?.isMainWindow == true }) {
                groups.insert(group, at: 0)
            } else {
                groups.append(group)
            }
        }
        try store(groups)
    }
}

extension App {
    func scheduleSession() {
        guard !session.restoring, !quitting, session.timer == nil else { return }
        session.timer = Timer.scheduledTimer(withTimeInterval: 2, repeats: false) { [weak self] _ in
            guard let self else { return }
            self.session.timer = nil
            do { try self.session.write(self.editors) } catch {
                for item in self.editors where !item.pro {
                    item.status.stringValue = "복구본 저장 실패 · ⌘S로 저장"
                }
            }
        }
    }

    func checkpoint() -> Bool {
        do {
            try session.write(editors)
            return true
        } catch {
            showError(error)
            return false
        }
    }

    func restoreLight() {
        guard !session.restoring, !editors.contains(where: { !$0.pro }) else { return }
        session.restoring = true
        defer { session.restoring = false }
        do {
            try reopenGroups(session.read())
        } catch {
            // Preserve unreadable encrypted data even if a later clean quit writes a new session.
            let backup = dataFolder.appendingPathComponent("Recovery-\(UUID().uuidString)")
            do {
                try FileManager.default.moveItem(at: session.folder, to: backup)
                showError(
                    EditorError(
                        message: "세션을 복원할 수 없어 복구본을 보관했습니다.\n\(backup.path)\n\(error.localizedDescription)"))
            } catch {
                session.blockWrites = true
                showError(error)
            }
        }
    }

    func reopenGroups(_ groups: [[LightTab]]) throws {
        var skipped = [String]()
        for group in groups.reversed() {
            var last: EditorWindow?
            var selected: EditorWindow?
            for tab in group {
                let editor = light(tabIn: last)
                do {
                    try tab.restore(in: editor)
                    last = editor
                    if tab.selected { selected = editor }
                } catch {
                    editor.close()
                    if tab.draft != nil { throw error }
                    if let path = tab.path { skipped.append(path) }
                }
            }
            selected?.showWindow(nil)
        }
        if !skipped.isEmpty {
            showError(EditorError(message: "다시 열지 못한 파일\n" + skipped.joined(separator: "\n")))
        }
    }
}
