import AppKit
import SwiftUI

extension App {
    @objc func showSettings(_ sender: Any?) {
        settingsWindow.showWindow(sender)
    }
}

final class SettingsWindow: NSWindowController, NSWindowDelegate {
    private let preferences: Preferences

    init(preferences: Preferences) {
        self.preferences = preferences
        let host = NSHostingController(rootView: SettingsView(preferences: preferences))
        let window = NSWindow(contentViewController: host)
        window.styleMask = [.titled, .closable, .miniaturizable]
        window.title = "NoteXX 설정"
        window.setContentSize(host.view.fittingSize)
        window.tabbingMode = .disallowed
        window.isReleasedWhenClosed = false
        window.center()
        super.init(window: window)
        window.delegate = self
    }

    required init?(coder: NSCoder) { nil }

    func windowDidBecomeMain(_ notification: Notification) {
        preferences.app.proMenuItems.forEach { $0.isHidden = true }
    }

    @objc func closeTab(_ sender: Any?) { window?.performClose(sender) }
}

private struct SettingsView: View {
    @ObservedObject var preferences: Preferences
    @State private var pro = false

    var body: some View {
        Form {
            Section {
                Picker("화면 모드", selection: $preferences.appearance) {
                    Text("시스템 설정").tag("system")
                    Text("라이트").tag("light")
                    Text("다크").tag("dark")
                }
                .pickerStyle(.segmented)
            } header: {
                Label("일반", systemImage: "gearshape")
            }
            editor
            DateSettings(preferences: preferences)
            #if SPARKLE
                UpdateSettings(updates: preferences.app.updates)
            #endif
        }
        .formStyle(.grouped)
        .toggleStyle(.switch)
        .frame(width: 530, height: 620)
    }

    private var editor: some View {
        let style = preferences.style(pro: pro)
        return Section {
            Toggle(
                "Light와 Pro를 따로 설정",
                isOn: Binding(
                    get: { preferences.separate },
                    set: { preferences.setSeparate($0, usingPro: pro) }))
            if preferences.separate {
                Picker("적용 대상", selection: $pro) {
                    Text("Light").tag(false)
                    Text("Pro").tag(true)
                }
                .pickerStyle(.segmented)
                .onChange(of: pro) { preferences.syncFontPanel(pro: $0) }
                Text("따로 설정을 끄면 현재 선택한 모드의 설정이 두 모드에 적용됩니다.")
                    .font(.callout).foregroundStyle(.secondary)
            }
            Toggle(
                "자동 줄 바꿈",
                isOn: Binding(
                    get: { style.wrap },
                    set: { wrap in preferences.edit(pro: pro) { $0.wrap = wrap } }))
            LabeledContent("글꼴") {
                Text(style.font.displayName ?? style.name).lineLimit(1)
                Button("선택…") { preferences.chooseFont(pro: pro) }
            }
            LabeledContent("글자 크기") {
                Stepper(
                    "\(style.size) pt",
                    value: Binding(
                        get: { style.size },
                        set: { size in preferences.edit(pro: pro) { $0.size = size } }), in: 8...72)
            }
            HStack {
                Text("한글 Aa 0123").font(Font(style.font)).lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityLabel("글꼴 미리 보기")
                Button("글꼴 기본값 복원") {
                    preferences.edit(pro: pro) {
                        $0.name = EditorStyle().name
                        $0.size = EditorStyle().size
                    }
                }
            }
        } header: {
            Label("편집기", systemImage: "textformat")
        }
    }
}

private struct DateSettings: View {
    @ObservedObject var preferences: Preferences
    @State private var pattern: String
    @State private var core = Core()

    init(preferences: Preferences) {
        self.preferences = preferences
        _pattern = State(initialValue: preferences.dateFormat)
    }

    var body: some View {
        let value = pattern.trimmingCharacters(in: .whitespacesAndNewlines)
        let preview = Result { try core.dateText(value) }
        return Section {
            HStack {
                TextField("시간/날짜 형식 (F5)", text: $pattern, prompt: Text("시스템 기본값"))
                Button("저장") { preferences.dateFormat = value }
                    .disabled(value == preferences.dateFormat || (try? preview.get()) == nil)
            }
            switch preview {
            case .success(let text):
                LabeledContent("미리 보기", value: text)
            case .failure(let error):
                Text(error.localizedDescription).foregroundStyle(.red)
            }
        } header: {
            Label("시간 및 날짜", systemImage: "calendar")
        } footer: {
            Text("예시  YYYY-MM-DD HH:mm:ss  ·  비워 두고 저장하면 시스템 기본값을 사용합니다.")
        }
    }
}

#if SPARKLE
    private struct UpdateSettings: View {
        @ObservedObject var updates: Updates

        var body: some View {
            Section {
                Toggle("자동 업데이트", isOn: $updates.automatic)
                LabeledContent(
                    "NoteXX " + (Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "")
                ) {
                    Button("업데이트 확인…") { updates.check() }
                }
            } header: {
                Label("업데이트", systemImage: "arrow.triangle.2.circlepath")
            }
        }
    }
#endif
