import AppKit

extension NSMenu {
    @discardableResult
    func item(
        _ title: String, _ action: Selector, _ key: String = "",
        _ modifiers: NSEvent.ModifierFlags = .command, tag: Int = 0, target: AnyObject? = nil
    ) -> NSMenuItem {
        let item = addItem(withTitle: title, action: action, keyEquivalent: key)
        item.keyEquivalentModifierMask = modifiers
        item.target = target
        item.tag = tag
        return item
    }

    func group(_ title: String) -> NSMenu {
        let menu = NSMenu(title: title)
        let item = NSMenuItem()
        item.submenu = menu
        addItem(item)
        return menu
    }

    func separator() { addItem(.separator()) }
}

extension EditorWindow {
    static let noteTitles = [
        "새 노트북…", "하위 노트북 추가…", "노트북 이름 변경…", "빈 노트북 삭제…",
        "제목 및 본문 검색", "노트 제목 변경", "노트 이동…", "휴지통으로 이동…",
        "노트북 폴더 열기", "휴지통 폴더 열기", "새로 고침",
    ]
}

extension App {
    func applicationDockMenu(_ sender: NSApplication) -> NSMenu? {
        let menu = NSMenu()
        menu.item("Light", #selector(showLight), target: self)
        menu.item("Pro", #selector(showPro), target: self)
        menu.separator()
        menu.item("새 스티커 메모", #selector(newSticky), target: self)
        menu.item("스티커 메모 모두 보기", #selector(showStickies), target: self)
        return menu
    }

    func makeMenu() -> NSMenu {
        let bar = NSMenu()
        let shift: NSEvent.ModifierFlags = [.command, .shift]
        let app = bar.group("NoteXX")
        app.item("NoteXX 정보", #selector(NSApplication.orderFrontStandardAboutPanel(_:)))
        #if SPARKLE
            updates.addMenuItems(to: app)
        #endif
        app.separator()
        app.item("설정…", #selector(showSettings(_:)), ",", target: self)
        app.separator()
        app.item("NoteXX 가리기", #selector(NSApplication.hide(_:)), "h")
        app.item("다른 앱 가리기", #selector(NSApplication.hideOtherApplications(_:)), "h", [.command, .option])
        app.item("모두 보기", #selector(NSApplication.unhideAllApplications(_:)))
        app.separator()
        app.item("NoteXX 종료", #selector(NSApplication.terminate(_:)), "q")

        let file = bar.group("파일")
        file.item("새 창 또는 새 노트", #selector(newDocument), "n", target: self)
        file.item("새 Light 탭", #selector(newTab), "t", target: self)
        file.item("새 스티커 메모", #selector(newSticky), "n", [.command, .option], target: self)
        file.item("스티커 메모 모두 보기", #selector(showStickies), target: self)
        file.separator()
        file.item("열기 또는 가져오기…", #selector(openDocument), "o", target: self)
        if !App.testing && FileManager.default.fileExists(atPath: session.legacyFile.path) {
            file.item("이전 Light 세션 가져오기…", #selector(importLegacySession(_:)), target: self)
        }
        file.item("Light / Pro 전환", #selector(switchMode), "o", shift, target: self)
        file.separator()
        file.item("저장", #selector(EditorWindow.saveDocument), "s")
        file.item("다른 이름으로 저장 또는 내보내기…", #selector(EditorWindow.saveAs), "s", shift)
        file.item("Pro에 노트로 복사", #selector(EditorWindow.copyToPro))
        file.separator()
        file.item("닫기", #selector(EditorWindow.closeTab), "w")

        let edit = bar.group("편집")
        edit.item("실행 취소", Selector(("undo:")), "z")
        edit.item("다시 실행", Selector(("redo:")), "z", shift)
        edit.separator()
        edit.item("잘라내기", #selector(NSText.cut(_:)), "x")
        edit.item("복사", #selector(NSText.copy(_:)), "c")
        edit.item("붙여넣기", #selector(NSText.paste(_:)), "v")
        edit.item("모두 선택", #selector(NSText.selectAll(_:)), "a")
        edit.item("시간/날짜", #selector(SourceView.insertDateTime(_:)), String(UnicodeScalar(NSF5FunctionKey)!), [])
        edit.separator()
        for (label, key, mod, action) in [
            ("찾기…", "f", NSEvent.ModifierFlags.command, NSTextFinder.Action.showFindInterface),
            ("찾기 및 바꾸기…", "f", [.command, .option], .showReplaceInterface),
            ("다음 찾기", "g", .command, .nextMatch), ("이전 찾기", "g", shift, .previousMatch),
        ] {
            edit.item(
                label, #selector(NSTextView.performTextFinderAction(_:)), key, mod, tag: Int(action.rawValue))
        }

        let notes = bar.group("노트")
        for (i, label) in EditorWindow.noteTitles.enumerated() {
            if [4, 8].contains(i) { notes.separator() }
            let key = [0: "n", 4: "f", 6: "m", 10: "r"][i] ?? ""
            notes.item(label, #selector(EditorWindow.noteCommand), key, i == 10 ? .command : shift, tag: i)
        }

        let format = bar.group("Markdown")
        for (i, label) in [
            "제목 1", "제목 2", "제목 3", "굵게", "기울임꼴", "취소선", "코드", "링크", "인용문", "글머리 기호", "번호 매기기", "체크리스트",
        ].enumerated() {
            if [3, 8].contains(i) { format.separator() }
            let key = [3: "b", 4: "i", 5: "x", 6: "e", 7: "k"][i] ?? ""
            format.item(label, #selector(EditorWindow.mark), key, i == 5 ? shift : .command, tag: i)
        }

        proMenuItems = bar.items.filter { $0.submenu === notes || $0.submenu === format }
        let view = bar.group("보기")
        for (i, label) in EditorWindow.views.enumerated() {
            view.item(
                label, #selector(EditorWindow.setMode), ["e", "p", "p"][i], i == 2 ? .command : shift, tag: i)
        }
        view.separator()
        view.item("노트북과 노트를 한 열로 표시", #selector(EditorWindow.toggleNavigation))
        view.separator()
        proMenuItems += view.items
        proMenuItems.forEach { $0.isHidden = true }
        view.item("자동 줄 바꿈", #selector(EditorWindow.toggleWrap))
        view.item("글꼴 선택…", #selector(EditorWindow.chooseFont), "t", shift)
        view.item("확대", #selector(EditorWindow.zoomText), "=", tag: 1)
        view.item("축소", #selector(EditorWindow.zoomText), "-", tag: -1)
        view.item("기본 크기", #selector(EditorWindow.zoomText), "0")

        let windows = bar.group("윈도우")
        windows.item("최소화", #selector(NSWindow.performMiniaturize(_:)), "m")
        windows.item("확대/축소", #selector(NSWindow.performZoom(_:)))
        windows.item("다음 탭", #selector(NSWindow.selectNextTab(_:)), "]", shift)
        windows.item("이전 탭", #selector(NSWindow.selectPreviousTab(_:)), "[", shift)
        NSApp.windowsMenu = windows
        let help = bar.group("도움말")
        help.item("NoteXX 사용법", #selector(self.help), target: self)
        NSApp.helpMenu = help
        return bar
    }
}
