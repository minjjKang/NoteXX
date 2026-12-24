use crate::{
    document::{Encoding, Eol},
    markdown::Mark,
    settings::Theme,
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum View {
    #[default]
    Write,
    Styled,
    Split,
    Preview,
}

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
    Type,
    Encoding,
    Eol,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmd {
    New,
    NewWindow,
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
    Theme(Theme),
    FontPage,
    FontFamily,
    FontSize,
    FontStyle,
    FontStep(i8),
    FontReset,
    Choice(usize),
    Background,
    Automatic,
    CheckUpdate,
    Wrap,
    Alias,
    NoteXXAlias,
    View(View),
    Mark(Mark),
    Markdown(bool),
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
    Delete,
    Divider,
}

impl Cmd {
    pub fn hint(self) -> &'static str {
        use crate::command::Search as S;
        use crate::command::View as V;
        use crate::markdown::Mark as M;
        use Cmd::*;
        match self {
            New => "새 탭 (Ctrl+T)",
            NewWindow => "새 창 (Ctrl+N)",
            CloseTab(_) => "탭 닫기 (Ctrl+W)",
            Show(Menu::Tabs) => "열린 탭 목록",
            Show(Menu::Heading) => "제목 수준",
            Show(Menu::Format) => "Markdown 서식",
            Show(Menu::List) => "목록 형식",
            Show(Menu::Zoom) => "확대/축소",
            Show(Menu::Type) => "저장 형식",
            Show(Menu::Eol) => "줄 바꿈 방식",
            Show(Menu::Encoding) => "파일 인코딩",
            Panel => "설정 (Ctrl+,)",
            Back => "뒤로 (Esc)",
            FontPage => "편집기 글꼴 설정",
            FontFamily => "설치된 글꼴",
            FontSize => "글꼴 크기",
            FontStyle => "글꼴 스타일",
            FontStep(1) => "글꼴 크게",
            FontStep(_) => "글꼴 작게",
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
