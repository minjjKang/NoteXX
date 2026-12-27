import AppKit
import CryptoKit
import Security

// Only an explicit File menu action may request access to the old Keychain item.
extension App {
    @objc func importLegacySession(_ sender: NSMenuItem) {
        guard !App.testing, !session.restoring else { return }
        let alert = NSAlert()
        alert.messageText = "이전 Light 세션을 가져오시겠습니까?"
        alert.informativeText = "이전 복구본을 열 때 Mac에서 키체인 암호를 요청할 수 있습니다. 현재 작업은 그대로 두고 이전 문서를 추가로 엽니다."
        alert.addButton(withTitle: "가져오기")
        alert.addButton(withTitle: "취소").keyEquivalent = "\u{1b}"
        guard alert.runModal() == .alertFirstButtonReturn else { return }

        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: "com.github.minjjKang.NoteXX.session",
            kSecAttrAccount as String: "Light",
            kSecReturnData as String: true,
        ]
        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        if status == errSecUserCanceled { return }
        guard status == errSecSuccess, let data = item as? Data, data.count == 32 else {
            showError(EditorError(message: "이전 복구 키를 열지 못했습니다. 기존 복구본은 그대로 보관합니다."))
            return
        }
        do {
            try importLegacySession(using: SymmetricKey(data: data))
            sender.isHidden = true
        } catch {
            showError(error)
        }
    }

    func importLegacySession(using key: SymmetricKey) throws {
        let groups = try LightSession.decode(session.legacyFile, using: key)
        // In Pro-only mode the current Light session may still be on disk.
        restoreLight()
        session.restoring = true
        defer { session.restoring = false }
        try reopenGroups(groups)
        try session.write(editors)
        let backup = dataFolder.appendingPathComponent("session-keychain-\(UUID().uuidString).dat")
        try FileManager.default.moveItem(at: session.legacyFile, to: backup)
    }
}
