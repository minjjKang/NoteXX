mod content;
mod files;

pub fn choose_color(
    owner: windows_sys::Win32::Foundation::HWND,
    initial: u32,
) -> std::io::Result<Option<u32>> {
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    let mut swatches = [0xffffff; 16];
    let mut dialog = CHOOSECOLORW {
        lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: owner,
        rgbResult: initial.swap_bytes() >> 8,
        lpCustColors: swatches.as_mut_ptr(),
        Flags: CC_RGBINIT | CC_FULLOPEN,
        ..Default::default()
    };
    unsafe {
        if ChooseColorW(&mut dialog) != 0 {
            Ok(Some(dialog.rgbResult.swap_bytes() >> 8))
        } else if CommDlgExtendedError() == 0 {
            Ok(None)
        } else {
            Err(std::io::Error::other("색상 선택 창을 열 수 없습니다."))
        }
    }
}
use crate::{
    command::{Cmd, LibraryCmd as Lib, Menu, Mode, Search, View},
    document::{wide, Encoding, Eol},
    edit::{Edit, EM_CANREDO},
    font::{self, Font, Style, MAX_SIZE, MIN_SIZE},
    layout::Display,
    markdown::Mark,
    popup::Popup,
};
pub use content::{date_format, prompt};
pub use files::{open, save_as};
use std::io;
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{HWND, POINT},
        UI::{
            Controls::{EM_CANUNDO, EM_GETSEL, EM_SETSEL},
            WindowsAndMessaging::*,
        },
    },
};

pub fn message(hwnd: HWND, text: &str, options: u32) -> i32 {
    content::message(hwnd, text, options).unwrap_or_else(|_| {
        // Last resort if Windows cannot create the custom controls.
        unsafe { MessageBoxW(hwnd, wide(text).as_ptr(), w!("NoteXX"), options) }
    })
}
pub fn error(hwnd: HWND, text: impl std::fmt::Display) {
    message(hwnd, &text.to_string(), MB_OK | MB_ICONERROR);
}
pub fn confirm(hwnd: HWND, title: &str, text: &str, action: &'static str) -> bool {
    content::confirm(hwnd, title, text, action).unwrap_or_else(|_| unsafe {
        MessageBoxW(
            hwnd,
            wide(text).as_ptr(),
            wide(title).as_ptr(),
            MB_ICONQUESTION | MB_YESNO | MB_DEFBUTTON2,
        ) == IDYES
    })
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

    fn edit_actions(&mut self, ed: Edit, read_only: bool, images: bool, selected: bool) {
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

pub enum ImageAction {
    Copy,
    OpenFolder,
    Reset,
}
pub fn image_menu(hwnd: HWND, pt: POINT, dark: bool, can_reset: bool) -> Option<ImageAction> {
    let mut m = Popup::new();
    m.item("이미지 복사(&C)", Cmd::Copy);
    m.item("이미지 파일 위치 열기(&O)", Cmd::Library(Lib::OpenFolder));
    m.sep();
    m.option("이미지 크기 초기화(&R)", Cmd::Choice(0), false, can_reset);
    match m.show(hwnd, pt, false, dark)? {
        Cmd::Copy => Some(ImageAction::Copy),
        Cmd::Library(Lib::OpenFolder) => Some(ImageAction::OpenFolder),
        Cmd::Choice(0) => Some(ImageAction::Reset),
        _ => None,
    }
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
        m.clipboard_actions(crate::frame::has_selection(hwnd, ed), mode == Mode::Pro);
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

fn sticky_items(m: &mut Popup) {
    m.sep();
    m.item("새 스티커 메모\tCtrl+Alt+N", Cmd::NewSticky);
    m.item("스티커 메모 모두 보기", Cmd::ShowStickies);
    m.sep();
}

pub fn tray(hwnd: HWND, dark: bool) -> Option<Cmd> {
    let mut m = Popup::new();
    m.item("NoteXX 열기", Cmd::Reopen);
    m.item("새 Light 창", Cmd::NewWindow);
    m.item("Pro 열기", Cmd::OpenPro);
    sticky_items(&mut m);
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
            m.item("새 노트(&N)\tCtrl+N", Cmd::Library(Lib::NewNote));
            m.item("새 노트북(&B)...\tCtrl+Shift+N", Cmd::Library(Lib::NewBook));
            m.item("하위 노트북 추가...", Cmd::Library(Lib::NewChild));
            m.item("노트 가져오기(&O)...\tCtrl+O", Cmd::Open);
            if d.has_document() {
                m.item("저장(&S)\tCtrl+S", Cmd::Save);
                m.item("사본 내보내기(&A)...\tCtrl+Shift+S", Cmd::SaveAs);
            }
            sticky_items(&mut m);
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
            sticky_items(&mut m);
            m.item("Pro 열기\tCtrl+Shift+O", Cmd::OpenPro);
            m.item("Pro에 노트로 복사", Cmd::CopyToPro);
            m.sep();
            m.item("탭 닫기(&W)\tCtrl+W", Cmd::Close);
            m.item("창 닫기(&C)\tCtrl+Q", Cmd::CloseWindow);
        }
        Menu::Edit => {
            if d.pro.is_some() {
                m.item("제목 및 본문 검색\tCtrl+Shift+F", Cmd::Library(Lib::Filter));
                m.sep();
            }
            if d.has_document() {
                m.edit_actions(
                    ed,
                    readonly,
                    d.pro.is_some(),
                    crate::frame::has_selection(hwnd, ed),
                );
                m.sep();
                m.option("시간/날짜\tF5", Cmd::InsertDateTime, false, !readonly);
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
            if d.pro.is_some() && d.has_document() {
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
                m.check(
                    "현재 줄에만 Markdown 기호 표시",
                    Cmd::HideMarkdown,
                    d.settings.hide_markdown,
                );
            }
            if let Some(pro) = &d.pro {
                m.check(
                    "노트북과 노트를 한 열로 표시(&N)",
                    Cmd::Library(Lib::StackLists),
                    pro.navigation.stacked,
                );
                m.sep();
            }
            m.check("자동 줄 바꿈(&W)\tAlt+Z", Cmd::Wrap, d.current_view().wrap);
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
        Menu::Books | Menu::Notes | Menu::Book | Menu::BookIcon | Menu::Note | Menu::Move => {
            let pro = d.pro.as_ref()?;
            match kind {
                Menu::Books | Menu::Move => {
                    for (i, book) in pro.books.iter().enumerate() {
                        if i > 0 && book.style.divider {
                            m.sep();
                        }
                        let move_to = kind == Menu::Move;
                        let dest = if move_to {
                            Lib::MoveTo(i)
                        } else {
                            Lib::Book(i)
                        };
                        m.option(
                            &book.name.replace('\\', " › ").replace('&', "&&"),
                            Cmd::Library(dest),
                            i == pro.selected,
                            !move_to || i != pro.selected,
                        );
                    }
                    if kind == Menu::Books {
                        m.sep();
                        m.item("새 노트북...\tCtrl+Shift+N", Cmd::Library(Lib::NewBook));
                        m.item("하위 노트북 추가...", Cmd::Library(Lib::NewChild));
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
                        "제목 및 본문 검색...\tCtrl+Shift+F",
                        Cmd::Library(Lib::Filter),
                    );
                    m.item("새 노트\tCtrl+N", Cmd::Library(Lib::NewNote));
                }
                Menu::BookIcon => {
                    use crate::notebook::BookIcon;
                    let icon = &pro.books.get(pro.selected)?.style.icon;
                    m.check(
                        "기본 아이콘",
                        Cmd::Library(Lib::BookColor(None)),
                        *icon == BookIcon::Default,
                    );
                    m.check(
                        "이모지 또는 기호...",
                        Cmd::Library(Lib::BookEmoji),
                        matches!(icon, BookIcon::Emoji(_)),
                    );
                    m.sep();
                    for (label, color) in [
                        ("빨강", 0xe04c55),
                        ("주황", 0xe57b26),
                        ("노랑", 0xd5a000),
                        ("초록", 0x2ba061),
                        ("청록", 0x0da6ac),
                        ("파랑", 0x3885ef),
                        ("보라", 0x915de5),
                        ("분홍", 0xe25596),
                    ] {
                        m.check(
                            label,
                            Cmd::Library(Lib::BookColor(Some(color))),
                            *icon == BookIcon::Color(color),
                        );
                    }
                }
                Menu::Book => {
                    m.item("새 노트북...\tCtrl+Shift+N", Cmd::Library(Lib::NewBook));
                    m.item("하위 노트북 추가...", Cmd::Library(Lib::NewChild));
                    m.item("노트북 이름 변경\tF2", Cmd::Library(Lib::RenameBook));
                    m.sep();
                    let current = pro.books.get(pro.selected)?;
                    let sibling = |row: &crate::layout::Row| {
                        std::path::Path::new(&row.name).parent()
                            == std::path::Path::new(&current.name).parent()
                    };
                    m.option(
                        "위로 이동\tShift+↑",
                        Cmd::Library(Lib::MoveBook { down: false }),
                        false,
                        pro.books[..pro.selected].iter().any(sibling),
                    );
                    m.option(
                        "아래로 이동\tShift+↓",
                        Cmd::Library(Lib::MoveBook { down: true }),
                        false,
                        pro.books[pro.selected + 1..].iter().any(sibling),
                    );
                    m.option(
                        if current.style.divider {
                            "위 구분선 제거"
                        } else {
                            "위에 구분선 추가"
                        },
                        Cmd::Library(Lib::ToggleBookDivider),
                        false,
                        pro.selected > 0 || current.style.divider,
                    );
                    m.item("노트북 아이콘...", Cmd::Show(Menu::BookIcon));
                    m.sep();
                    m.item("폴더 열기", Cmd::Library(Lib::OpenFolder));
                    m.item("휴지통 폴더 열기", Cmd::Library(Lib::OpenTrash));
                    m.item("새로 고침\tCtrl+R", Cmd::Library(Lib::Refresh));
                    m.sep();
                    m.option(
                        "빈 노트북 삭제...",
                        Cmd::Library(Lib::RemoveBook),
                        false,
                        pro.books.len() > 1 && pro.book_empty && !pro.has_children,
                    );
                }
                Menu::Note if d.has_document() => {
                    m.item("제목 변경\tF2", Cmd::Library(Lib::RenameNote));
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
                    percent == d.current_view().zoom,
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
