mod name;
use crate::{
    command::{Cmd, LibraryCmd as Lib, Menu, Mode, Search, View},
    document::{wide, wide_os, Encoding, Eol},
    edit::{Edit, EM_CANREDO},
    font::{self, Font, Style, MAX_SIZE, MIN_SIZE},
    layout::Display,
    markdown::Mark,
    popup::Popup,
};
pub use name::prompt;
use std::{
    ffi::OsString,
    io,
    mem::size_of,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{HWND, POINT},
        UI::{
            Controls::{Dialogs::*, EM_CANUNDO, EM_GETSEL, EM_SETSEL},
            WindowsAndMessaging::*,
        },
    },
};

pub fn message(hwnd: HWND, text: &str, options: u32) -> i32 {
    unsafe { MessageBoxW(hwnd, wide(text).as_ptr(), w!("NoteXX"), options) }
}
pub fn error(hwnd: HWND, text: impl std::fmt::Display) {
    message(hwnd, &text.to_string(), MB_OK | MB_ICONERROR);
}
pub fn confirm(hwnd: HWND, text: &str) -> bool {
    message(hwnd, text, MB_ICONQUESTION | MB_YESNO | MB_DEFBUTTON2) == IDYES
}

fn file_dialog(owner: HWND, initial: Option<&Path>, mode: Mode) -> io::Result<Vec<PathBuf>> {
    let mut buffer = vec![0u16; 65536];
    let mut info = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFile: buffer.as_mut_ptr(),
        nMaxFile: buffer.len() as u32,
        nFilterIndex: 1,
        Flags: OFN_EXPLORER
            | OFN_ENABLESIZING
            | OFN_PATHMUSTEXIST
            | OFN_HIDEREADONLY
            | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    let filter;
    let ok = if let Some(path) = initial {
        if mode == Mode::Pro {
            filter = wide("Markdown 노트 (*.md)\0*.md\0모든 파일 (*.*)\0*.*\0");
            info.lpstrDefExt = w!("md");
            info.lpstrTitle = w!("노트 사본 내보내기");
        } else {
            filter = wide("텍스트 문서 (*.txt)\0*.txt\0모든 파일 (*.*)\0*.*\0");
            info.lpstrDefExt = w!("txt");
            info.lpstrTitle = w!("다른 이름으로 저장");
            if path
                .extension()
                .is_some_and(|ext| !ext.eq_ignore_ascii_case("txt"))
            {
                info.nFilterIndex = 2;
            }
        }
        info.lpstrFilter = filter.as_ptr();
        info.Flags |= OFN_OVERWRITEPROMPT | OFN_NOREADONLYRETURN;
        let init = wide_os(path.as_os_str());
        if init.len() <= buffer.len() {
            buffer[..init.len()].copy_from_slice(&init);
        }
        unsafe { GetSaveFileNameW(&mut info) }
    } else {
        if mode == Mode::Pro {
            info.lpstrTitle = w!("현재 노트북으로 사본 가져오기");
            filter = wide("Markdown 및 텍스트\0*.md;*.markdown;*.mdown;*.mkd;*.mkdn;*.txt;*.log\0모든 파일 (*.*)\0*.*\0");
        } else {
            filter = wide("텍스트 파일\0*.txt;*.log;*.md;*.markdown;*.mdown;*.mkd;*.mkdn\0모든 파일 (*.*)\0*.*\0");
        }
        info.lpstrFilter = filter.as_ptr();
        info.Flags |= OFN_FILEMUSTEXIST | OFN_ALLOWMULTISELECT;
        unsafe { GetOpenFileNameW(&mut info) }
    };
    if ok == 0 {
        let code = unsafe { CommDlgExtendedError() };
        if code != 0 {
            return Err(io::Error::other(format!(
                "파일 선택 창을 열지 못했습니다. (0x{code:04x})"
            )));
        }
        return Ok(Vec::new());
    }
    Ok(selected_paths(&buffer, initial.is_none()))
}

fn selected_paths(buf: &[u16], multi: bool) -> Vec<PathBuf> {
    let mut parts = buf
        .split(|c| *c == 0)
        .take_while(|s| !s.is_empty())
        .map(|s| PathBuf::from(OsString::from_wide(s)));
    let Some(first) = parts.next() else {
        return vec![];
    };
    if !multi {
        return vec![first];
    }
    let paths: Vec<_> = parts.map(|p| first.join(p)).collect();
    if paths.is_empty() {
        vec![first]
    } else {
        paths
    }
}

pub fn open(hwnd: HWND, mode: Mode) -> io::Result<Vec<PathBuf>> {
    file_dialog(hwnd, None, mode)
}
pub fn save_as(hwnd: HWND, initial: &Path, mode: Mode) -> io::Result<Option<PathBuf>> {
    Ok(file_dialog(hwnd, Some(initial), mode)?.into_iter().next())
}

pub fn font_choice(hwnd: HWND, pt: POINT, field: Cmd, mut font: Font, dark: bool) -> Option<Font> {
    let mut m = Popup::new();
    let mut names = Vec::new();
    match field {
        Cmd::FontFamily => {
            names = font::installed();
            let current = font.name();
            for (index, name) in names.iter().enumerate() {
                m.check(
                    &name.replace('&', "&&"),
                    Cmd::Choice(index),
                    name.eq_ignore_ascii_case(&current),
                );
            }
        }
        Cmd::FontStyle => {
            for (index, style) in Style::ALL.into_iter().enumerate() {
                m.check(style.name(), Cmd::Choice(index), font.style == style);
            }
        }
        Cmd::FontSize => {
            for size in MIN_SIZE..=MAX_SIZE {
                m.check(
                    &format!("{size} pt"),
                    Cmd::Choice(size as usize),
                    font.size == size,
                );
            }
        }
        _ => return None,
    }
    let Cmd::Choice(i) = m.show(hwnd, pt, false, dark)? else {
        return None;
    };
    match field {
        Cmd::FontFamily => font.face = font::family(names.get(i)?)?,
        Cmd::FontStyle => font.style = *Style::ALL.get(i)?,
        Cmd::FontSize => font.size = (i as u8).clamp(MIN_SIZE, MAX_SIZE),
        _ => return None,
    }
    Some(font)
}

impl Popup {
    fn clipboard_actions(&mut self, selected: bool, images: bool) {
        self.option("잘라내기(&T)\tCtrl+X", Cmd::Cut, false, selected);
        self.option("복사(&C)\tCtrl+C", Cmd::Copy, false, selected);
        self.option(
            "붙여넣기(&P)\tCtrl+V",
            Cmd::Paste,
            false,
            can_paste() || (images && crate::images::available()),
        );
        self.option("삭제(&D)\tDel", Cmd::Delete, false, selected);
        self.quick_actions();
        self.sep();
    }

    fn edit_actions(&mut self, ed: Edit, read_only: bool, images: bool) {
        let r = ed.selection();
        let selected = r.end > r.start;
        self.option(
            "실행 취소(&U)\tCtrl+Z",
            Cmd::Undo,
            false,
            !read_only && ed.command(EM_CANUNDO),
        );
        self.option(
            "다시 실행(&R)\tCtrl+Y",
            Cmd::Redo,
            false,
            !read_only && ed.command(EM_CANREDO),
        );
        self.sep();
        self.option(
            "잘라내기(&T)\tCtrl+X",
            Cmd::Cut,
            false,
            !read_only && selected,
        );
        self.option("복사(&C)\tCtrl+C", Cmd::Copy, false, selected);
        self.option(
            "붙여넣기(&P)\tCtrl+V",
            Cmd::Paste,
            false,
            !read_only && (can_paste() || (images && crate::images::available())),
        );
        self.option("삭제(&D)\tDel", Cmd::Delete, false, !read_only && selected);
        self.item("모두 선택(&A)\tCtrl+A", Cmd::SelectAll);
    }
}

fn can_paste() -> bool {
    // CF_UNICODETEXT and CF_TEXT. Never open the clipboard just to build a menu.
    use windows_sys::Win32::System::DataExchange::IsClipboardFormatAvailable;
    unsafe { IsClipboardFormatAvailable(13) != 0 || IsClipboardFormatAvailable(1) != 0 }
}

pub fn context(
    hwnd: HWND,
    pt: POINT,
    ed: Edit,
    read_only: bool,
    dark: bool,
    mode: Mode,
) -> Option<Cmd> {
    let mut m = Popup::new();
    if read_only {
        let r = ed.selection();
        m.option("복사(&C)\tCtrl+C", Cmd::Copy, false, r.start != r.end);
        m.item("모두 선택(&A)\tCtrl+A", Cmd::SelectAll);
    } else {
        let r = ed.selection();
        m.clipboard_actions(r.start != r.end, mode == Mode::Pro);
        m.option(
            "실행 취소(&U)\tCtrl+Z",
            Cmd::Undo,
            false,
            ed.command(EM_CANUNDO),
        );
        m.option(
            "다시 실행(&R)\tCtrl+Y",
            Cmd::Redo,
            false,
            ed.command(EM_CANREDO),
        );
        m.sep();
        m.item("모두 선택(&A)\tCtrl+A", Cmd::SelectAll);
        m.item("찾기(&F)\tCtrl+F", Cmd::Search(Search::Find));
        m.item("바꾸기(&H)\tCtrl+H", Cmd::Search(Search::Replace));
    }
    m.show(hwnd, pt, false, dark)
}

// Search fields are plain EDIT controls with a separate undo stack.
pub fn field_context(hwnd: HWND, pt: POINT, field: HWND, dark: bool) {
    let mut m = Popup::new();
    let (mut start, mut end) = (0u32, 0u32);
    unsafe {
        SendMessageW(
            field,
            EM_GETSEL,
            (&mut start as *mut u32) as usize,
            (&mut end as *mut u32) as isize,
        );
        m.clipboard_actions(start != end, false);
        m.option(
            "실행 취소(&U)\tCtrl+Z",
            Cmd::Undo,
            false,
            SendMessageW(field, EM_CANUNDO, 0, 0) != 0,
        );
        m.option(
            "모두 선택(&A)\tCtrl+A",
            Cmd::SelectAll,
            false,
            GetWindowTextLengthW(field) > 0,
        );
    }
    let Some(cmd) = m.show(hwnd, pt, false, dark) else {
        return;
    };
    let (message, param) = match cmd {
        Cmd::Copy => (WM_COPY, 0),
        Cmd::Cut => (WM_CUT, 0),
        Cmd::Paste => (WM_PASTE, 0),
        Cmd::Delete => (WM_CLEAR, 0),
        Cmd::SelectAll => (EM_SETSEL, -1),
        Cmd::Undo => (WM_UNDO, 0),
        _ => return,
    };
    unsafe {
        SendMessageW(field, message, 0, param);
    }
}

pub fn tab(hwnd: HWND, pt: POINT, dark: bool, can_detach: bool) -> Option<Cmd> {
    let mut m = Popup::new();
    m.item("새 탭\tCtrl+T", Cmd::New);
    m.item("새 Light 창\tCtrl+N", Cmd::NewWindow);
    m.item("Pro에 노트로 복사", Cmd::CopyToPro);
    if can_detach {
        m.item("탭을 새 창으로 이동\tCtrl+Shift+M", Cmd::Detach);
    }
    m.sep();
    m.item("저장\tCtrl+S", Cmd::Save);
    m.item("다른 이름으로 저장...\tCtrl+Shift+S", Cmd::SaveAs);
    m.sep();
    m.item("탭 닫기\tCtrl+W", Cmd::Close);
    m.show(hwnd, pt, false, dark)
}

pub fn tray(hwnd: HWND, dark: bool) -> Option<Cmd> {
    let mut m = Popup::new();
    m.item("NoteXX 열기", Cmd::Reopen);
    m.item("새 Light 탭", Cmd::New);
    m.item("새 Light 창", Cmd::NewWindow);
    m.item("Pro 열기", Cmd::OpenPro);
    m.sep();
    m.item("완전히 종료", Cmd::Quit);
    let mut pt = POINT::default();
    unsafe {
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
    }
    let command = m.show(hwnd, pt, true, dark);
    unsafe {
        PostMessageW(hwnd, WM_NULL, 0, 0);
    }
    command
}

pub fn menu(
    hwnd: HWND,
    pt: POINT,
    kind: Menu,
    d: &Display,
    ed: Edit,
    readonly: bool,
) -> Option<Cmd> {
    let mut m = Popup::new();
    if !Cmd::Show(kind).allowed(d.mode()) {
        return None;
    }
    if matches!(
        kind,
        Menu::File | Menu::Edit | Menu::View | Menu::Heading | Menu::Format | Menu::List
    ) {
        m.bar = Some(kind);
    }
    match kind {
        Menu::File if d.pro.is_some() => {
            m.item("새 노트(&N)...\tCtrl+N", Cmd::Library(Lib::NewNote));
            m.item("새 노트북(&B)...\tCtrl+Shift+N", Cmd::Library(Lib::NewBook));
            m.item("노트 가져오기(&O)...\tCtrl+O", Cmd::Open);
            if d.has_document() {
                m.item("저장(&S)\tCtrl+S", Cmd::Save);
                m.item("사본 내보내기(&A)...\tCtrl+Shift+S", Cmd::SaveAs);
                m.item("노트 관리...", Cmd::Show(Menu::Note));
            }
            m.sep();
            m.item("노트북 관리...", Cmd::Show(Menu::Book));
            m.item("노트북 폴더 열기", Cmd::Library(Lib::OpenFolder));
            m.item("휴지통 폴더 열기", Cmd::Library(Lib::OpenTrash));
            m.item("새로 고침\tF5", Cmd::Library(Lib::Refresh));
            m.sep();
            m.item("새 Light 창\tCtrl+Shift+O", Cmd::NewWindow);
            m.item("Pro 창 닫기(&W)\tCtrl+W", Cmd::CloseWindow);
        }
        Menu::File => {
            m.item("새 탭(&T)\tCtrl+T", Cmd::New);
            m.item("새 Light 창(&N)\tCtrl+N", Cmd::NewWindow);
            if d.tabs.len() > 1 {
                m.item("탭을 새 창으로 이동(&M)\tCtrl+Shift+M", Cmd::Detach);
            }
            m.item("열기(&O)...\tCtrl+O", Cmd::Open);
            m.sep();
            m.item("저장(&S)\tCtrl+S", Cmd::Save);
            m.item("다른 이름으로 저장(&A)...\tCtrl+Shift+S", Cmd::SaveAs);
            m.sep();
            m.item("Pro 열기\tCtrl+Shift+O", Cmd::OpenPro);
            m.item("Pro에 노트로 복사", Cmd::CopyToPro);
            m.sep();
            m.item("탭 닫기(&W)\tCtrl+W", Cmd::Close);
            m.item("창 닫기(&C)\tCtrl+Q", Cmd::CloseWindow);
        }
        Menu::Edit => {
            if d.pro.is_some() {
                m.item(
                    "모든 노트 제목 검색\tCtrl+Shift+F",
                    Cmd::Library(Lib::Filter),
                );
                m.sep();
            }
            if d.has_document() {
                m.edit_actions(ed, readonly, d.pro.is_some());
                m.sep();
                m.item("찾기(&F)...\tCtrl+F", Cmd::Search(Search::Find));
                m.item("바꾸기(&H)...\tCtrl+H", Cmd::Search(Search::Replace));
                m.item("다음 찾기\tF3", Cmd::Find(false));
                m.item("이전 찾기\tShift+F3", Cmd::Find(true));
                if d.pro.is_some() {
                    m.sep();
                    m.item("Markdown 서식...", Cmd::Show(Menu::Format));
                }
            }
        }
        Menu::View => {
            if let Some(view) = &d.pro {
                m.check(
                    "노트북과 노트 목록",
                    Cmd::Library(Lib::Sidebar),
                    !view.collapsed,
                );
                m.item("노트북 선택...", Cmd::Show(Menu::Books));
                m.item("노트 선택...", Cmd::Show(Menu::Notes));
                m.sep();
                if d.has_document() {
                    m.check(
                        "편집(&E)\tCtrl+Shift+E",
                        Cmd::View(View::Write),
                        d.view == View::Write,
                    );
                    m.check(
                        "Markdown 편집 미리 보기(&L)\tCtrl+Shift+L",
                        Cmd::View(View::Styled),
                        d.view == View::Styled,
                    );
                    m.check(
                        "Markdown 분할 보기(&S)\tCtrl+Shift+P",
                        Cmd::View(View::Split),
                        d.view == View::Split,
                    );
                    m.check(
                        "Markdown 미리 보기(&P)\tCtrl+P",
                        Cmd::View(View::Preview),
                        d.view == View::Preview,
                    );
                    m.sep();
                }
            }
            m.check("자동 줄 바꿈(&W)\tAlt+Z", Cmd::Wrap, d.settings.wrap);
            m.item("확대\tCtrl++", Cmd::Zoom(10));
            m.item("축소\tCtrl+-", Cmd::Zoom(-10));
            m.item("기본 배율\tCtrl+0", Cmd::ZoomTo(100));
            m.sep();
            m.item("설정...\tCtrl+,", Cmd::Panel);
        }
        Menu::Format => {
            for (label, mark) in [
                ("제목", Mark::Heading(1)),
                ("굵게\tCtrl+B", Mark::Bold),
                ("기울임꼴\tCtrl+I", Mark::Italic),
                ("취소선\tCtrl+Shift+X", Mark::Strike),
                ("글머리 기호", Mark::Bullet),
                ("번호 매기기", Mark::Number),
                ("체크리스트", Mark::Task),
                ("인용문", Mark::Quote),
                ("코드\tCtrl+E", Mark::Code),
                ("링크\tCtrl+K", Mark::Link),
            ] {
                m.item(label, Cmd::Mark(mark));
            }
        }
        Menu::Heading => {
            for i in 1..=6 {
                m.item(&format!("제목 {i}\tH{i}"), Cmd::Mark(Mark::Heading(i)));
            }
        }
        Menu::List => {
            m.item("글머리 기호", Cmd::Mark(Mark::Bullet));
            m.item("번호 매기기", Cmd::Mark(Mark::Number));
            m.item("체크리스트", Cmd::Mark(Mark::Task));
        }
        Menu::Tabs => {
            for (i, t) in d.tabs.iter().enumerate() {
                let name = t.name.replace('&', "&&");
                m.check(
                    &format!("{}{}", if t.dirty { "• " } else { "" }, name),
                    Cmd::Tab(i),
                    i == d.active,
                );
            }
        }
        Menu::Books | Menu::Notes | Menu::Book | Menu::Note | Menu::Move => {
            let pro = d.pro.as_ref()?;
            match kind {
                Menu::Books | Menu::Move => {
                    for (i, book) in pro.books.iter().enumerate() {
                        let move_to = kind == Menu::Move;
                        let dest = if move_to {
                            Lib::MoveTo(i)
                        } else {
                            Lib::Book(i)
                        };
                        m.option(
                            &book.name.replace('&', "&&"),
                            Cmd::Library(dest),
                            i == pro.selected,
                            !move_to || i != pro.selected,
                        );
                    }
                    if kind == Menu::Books {
                        m.sep();
                        m.item("새 노트북...\tCtrl+Shift+N", Cmd::Library(Lib::NewBook));
                        m.item("노트북 관리...", Cmd::Show(Menu::Book));
                    }
                }
                Menu::Notes => {
                    for (i, note) in pro.notes.iter().enumerate() {
                        let label = if pro.filtering {
                            format!("{}  ·  {}", note.name, note.detail)
                        } else {
                            note.name.clone()
                        };
                        m.check(
                            &label.replace('&', "&&"),
                            Cmd::Library(Lib::Note(i)),
                            pro.current == Some(i),
                        );
                    }
                    if !pro.notes.is_empty() {
                        m.sep();
                    }
                    if pro.filtering {
                        m.item("검색 지우기", Cmd::Library(Lib::ClearFilter));
                    }
                    m.item(
                        "모든 노트 제목 검색...\tCtrl+Shift+F",
                        Cmd::Library(Lib::Filter),
                    );
                    m.item("새 노트...\tCtrl+N", Cmd::Library(Lib::NewNote));
                }
                Menu::Book => {
                    m.item("새 노트북...\tCtrl+Shift+N", Cmd::Library(Lib::NewBook));
                    m.item("노트북 이름 변경...", Cmd::Library(Lib::RenameBook));
                    m.item("폴더 열기", Cmd::Library(Lib::OpenFolder));
                    m.sep();
                    m.option(
                        "빈 노트북 삭제...",
                        Cmd::Library(Lib::RemoveBook),
                        false,
                        pro.books.len() > 1 && pro.book_empty,
                    );
                }
                Menu::Note if d.has_document() => {
                    m.item("제목 변경...\tF2", Cmd::Library(Lib::RenameNote));
                    m.option(
                        "다른 노트북으로 이동...\tCtrl+Shift+M",
                        Cmd::Show(Menu::Move),
                        false,
                        pro.books.len() > 1,
                    );
                    m.item("사본 내보내기...\tCtrl+Shift+S", Cmd::SaveAs);
                    m.sep();
                    m.item("휴지통으로 이동...", Cmd::Library(Lib::TrashNote));
                }
                _ => return None,
            }
        }
        Menu::Zoom => {
            for percent in [50, 75, 90, 100, 110, 125, 150, 175, 200, 250, 300] {
                m.check(
                    &format!("{percent}%"),
                    Cmd::ZoomTo(percent),
                    percent == d.settings.zoom,
                );
            }
        }
        Menu::Eol => {
            for e in Eol::ALL {
                m.check(e.name(), Cmd::Eol(e), e.name() == d.eol);
            }
        }
        Menu::Encoding => {
            for e in Encoding::ALL {
                m.check(e.name(), Cmd::Encoding(e), e.name() == d.encoding);
            }
        }
    }
    m.show(
        hwnd,
        pt,
        matches!(kind, Menu::Zoom | Menu::Encoding | Menu::Eol),
        d.dark,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_multiselect() {
        let buf = wide("C:\\문서\0하나.txt\0하나 더.md\0");
        assert_eq!(
            selected_paths(&buf, true),
            vec![
                PathBuf::from(r"C:\문서\하나.txt"),
                PathBuf::from(r"C:\문서\하나 더.md")
            ]
        );
        assert_eq!(
            selected_paths(&wide("C:\\문서\\한글.txt\0"), true),
            vec![PathBuf::from(r"C:\문서\한글.txt")]
        );
    }
}
