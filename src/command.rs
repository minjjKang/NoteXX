use crate::{
    document::{Encoding, Eol},
    markdown::Mark,
    settings::Theme,
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Light,
    Pro,
}

pub use crate::notebook::View;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Search {
    #[default]
    Closed,
    Find,
    Replace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Menu {
    File,
    Edit,
    View,
    Format,
    Heading,
    List,
    Tabs,
    Zoom,
    Encoding,
    Eol,
    Books,
    BookIcon,
    Notes,
    Book,
    Note,
    Move,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryCmd {
    NewBook,
    NewChild,
    NewNote,
    RenameBook,
    MoveBook { down: bool },
    ToggleBookDivider,
    BookColor(Option<u32>),
    BookEmoji,
    RenameNote,
    RemoveBook,
    TrashNote,
    Book(usize),
    Note(usize),
    MoveTo(usize),
    Filter,
    ClearFilter,
    Refresh,
    OpenFolder,
    OpenTrash,
    Sidebar,
    StackLists,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsPage {
    #[default]
    General,
    View,
    Info,
    Associations,
    Fonts,
}
impl SettingsPage {
    pub const NAV: [Self; 4] = [Self::General, Self::View, Self::Associations, Self::Info];
    pub fn label(self) -> &'static str {
        match self {
            Self::General => "일반",
            Self::View => "보기",
            Self::Info => "정보",
            Self::Fonts => "글꼴",
            Self::Associations => "파일 연결",
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmd {
    New,
    NewWindow,
    NewSticky,
    ShowStickies,
    OpenPro,
    CopyToPro,
    Library(LibraryCmd),
    Detach,
    Open,
    Save,
    SaveAs,
    Close,
    CloseWindow,
    Quit,
    Reopen,
    Minimize,
    Maximize,
    Tab(usize),
    CloseTab(usize),
    Cycle(bool),
    MoveTab(usize, usize),
    Show(Menu),
    Panel,
    Back,
    ViewTarget(Option<Mode>),
    Theme(Theme),
    Accent(crate::accent::Accent),
    Settings(SettingsPage),
    FontFamily,
    FontSize,
    FontStyle,
    FontStep(i8),
    FontReset,
    Choice(usize),
    Background,
    DateFormat,
    Automatic,
    CheckUpdate,
    ToggleExtension(Option<usize>),
    FileAssociations,
    Wrap,
    HideMarkdown,
    Alias,
    NoteXXAlias,
    View(View),
    Mark(Mark),
    Encoding(Encoding),
    Eol(Eol),
    Zoom(i32),
    ZoomTo(i32),
    Search(Search),
    Find(bool),
    ReplaceOne,
    ReplaceAll,
    MatchCase,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    InsertDateTime,
    Delete,
    Divider,
    BooksDivider,
    NotesDivider,
}

impl Cmd {
    // Cursor and viewport changes are captured with the next edit or on exit.
    pub fn changes_light_session(self) -> bool {
        use Cmd::*;
        matches!(
            self,
            New | Detach
                | Open
                | Save
                | SaveAs
                | Close
                | CloseWindow
                | Quit
                | Tab(_)
                | CloseTab(_)
                | Cycle(_)
                | MoveTab(_, _)
                | Encoding(_)
                | Eol(_)
                | ReplaceOne
                | ReplaceAll
                | Undo
                | Redo
                | Cut
                | Paste
                | Delete
        )
    }

    pub fn divider(self) -> bool {
        matches!(
            self,
            Self::Divider | Self::BooksDivider | Self::NotesDivider
        )
    }
    pub fn needs_document(self) -> bool {
        use Cmd::*;
        matches!(
            self,
            Mark(_)
                | View(_)
                | Save
                | SaveAs
                | Cut
                | Copy
                | Paste
                | SelectAll
                | InsertDateTime
                | Delete
                | Undo
                | Redo
                | Encoding(_)
                | Eol(_)
                | Search(_)
                | Find(_)
                | MatchCase
                | ReplaceOne
                | ReplaceAll
                | Show(
                    Menu::Format
                        | Menu::Heading
                        | Menu::List
                        | Menu::Move
                        | Menu::Note
                        | Menu::Encoding
                        | Menu::Eol
                )
                | Library(LibraryCmd::RenameNote | LibraryCmd::MoveTo(_) | LibraryCmd::TrashNote)
        )
    }
    /// Apply the same boundary to menus, hotkeys, toolbar and forwarded events.
    pub fn allowed(self, mode: Mode) -> bool {
        use Cmd::*;
        match self {
            New
            | Detach
            | Tab(_)
            | CloseTab(_)
            | Cycle(_)
            | MoveTab(_, _)
            | Show(Menu::Tabs)
            | CopyToPro
            | OpenPro => mode == Mode::Light,
            Mark(_)
            | View(_)
            | HideMarkdown
            | Divider
            | BooksDivider
            | NotesDivider
            | Library(_)
            | Show(
                Menu::Format
                | Menu::Heading
                | Menu::List
                | Menu::Books
                | Menu::Notes
                | Menu::Book
                | Menu::BookIcon
                | Menu::Note
                | Menu::Move,
            ) => mode == Mode::Pro,
            _ => true,
        }
    }

    pub fn hint(self) -> &'static str {
        use crate::command::Search as S;
        use crate::command::View as V;
        use crate::markdown::Mark as M;
        use Cmd::*;
        match self {
            New => "새 탭 (Ctrl+T)",
            NewWindow => "새 Light 창",
            OpenPro => "Pro 열기 (Ctrl+Shift+O)\n탭을 여기에 놓으면 Pro의 새 노트로 이동합니다.",
            Library(LibraryCmd::NewBook) => "새 노트북 (Ctrl+Shift+N)",
            Library(LibraryCmd::NewNote) => "새 노트 (Ctrl+N)",
            Library(LibraryCmd::RenameNote) => "노트 제목 변경 (F2)",
            Library(LibraryCmd::Filter) => "제목 및 본문 검색 (Ctrl+Shift+F)",
            Library(LibraryCmd::ClearFilter) => "검색 지우기 (Esc)",
            Library(LibraryCmd::Refresh) => "노트북 새로 고침 (Ctrl+R)",
            Library(LibraryCmd::OpenFolder) => "현재 노트북 폴더 열기",
            Library(LibraryCmd::StackLists) => "노트북과 노트를 한 열로 표시",
            Library(LibraryCmd::Sidebar) => "노트북과 노트 목록 표시/숨기기",
            Show(Menu::Book) => "노트북 관리",
            Show(Menu::Note) => "노트 관리",
            Show(Menu::Books) => "노트북 선택",
            Show(Menu::Notes) => "노트 선택",
            CloseTab(_) => "탭 닫기 (Ctrl+W)",
            Show(Menu::Tabs) => "열린 탭 목록",
            Show(Menu::Heading) => "제목 수준",
            Show(Menu::Format) => "Markdown 서식",
            Show(Menu::List) => "목록 형식",
            Show(Menu::Zoom) => "확대/축소",
            Show(Menu::Eol) => "줄 바꿈 방식",
            Show(Menu::Encoding) => "파일 인코딩",
            Panel => "설정 (Ctrl+,)",
            Back => "뒤로 (Esc)",
            Settings(page) => page.label(),
            FontFamily => "설치된 글꼴",
            FontSize => "글꼴 크기",
            FontStyle => "글꼴 스타일",
            FontStep(1) => "글꼴 크게",
            FontStep(_) => "글꼴 작게",
            DateFormat => "시간/날짜 형식 (F5)",
            Automatic => "자동 업데이트",
            CheckUpdate => "업데이트 확인",
            FontReset => "글꼴 기본값 복원",
            Mark(M::Bold) => "굵게 (Ctrl+B)",
            Mark(M::Italic) => "기울임꼴 (Ctrl+I)",
            Mark(M::Strike) => "취소선 (Ctrl+Shift+X)",
            Mark(M::Code) => "코드 (Ctrl+E)",
            Mark(M::Quote) => "인용문",
            Mark(M::Link) => "링크 (Ctrl+K)",
            Mark(M::Task) => "체크리스트",
            View(V::Write) => "편집 (Ctrl+Shift+E)",
            View(V::Styled) => "Markdown 편집 미리 보기 (Ctrl+Shift+L)",
            View(V::Split) => "Markdown 분할 보기 (Ctrl+Shift+P)",
            View(V::Preview) => "Markdown 미리 보기 (Ctrl+P)",
            Search(S::Find) => "찾기 (Ctrl+F)",
            Search(S::Closed) => "찾기 닫기 (Esc)",
            Search(S::Replace) => "바꾸기 (Ctrl+H)",
            Find(false) => "다음 찾기 (Enter)",
            Find(true) => "이전 찾기 (Shift+Enter)",
            MatchCase => "대소문자 구분",
            Minimize => "최소화",
            CloseWindow => "창 닫기 (Ctrl+Q, Alt+F4)",
            Maximize => "최대화 / 복원",
            _ => "",
        }
    }
}
