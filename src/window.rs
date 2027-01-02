mod pro;
pub mod session;
use crate::{
    alias,
    command::{Cmd, Mode, Search, SettingsPage, View},
    dialog,
    document::{self, wide, Format, Stamp},
    edit::{Edit, Pictures, Syntax, TextIndex, EM_REDO},
    frame::Frame,
    layout::{TabFace, TabTarget},
    markdown,
    notebook::Library,
    paint::Palette,
    settings::Settings,
};
use std::{
    io,
    path::{Path, PathBuf},
    rc::Rc,
};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    UI::{
        Controls::{EM_CANUNDO, EM_SETSEL, EM_UNDO},
        Input::KeyboardAndMouse::{GetFocus, SetFocus},
        WindowsAndMessaging::*,
    },
};

const PREVIEW_LIMIT: i32 = 2 * 1024 * 1024;

pub(crate) fn current_date_time(pattern: &str) -> io::Result<String> {
    use std::ptr::null;
    use windows_sys::Win32::{
        Foundation::SYSTEMTIME,
        Globalization::{GetDateFormatEx, GetTimeFormatEx, DATE_SHORTDATE, TIME_NOSECONDS},
        System::SystemInformation::GetLocalTime,
    };

    let mut now = SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut now) };
    if !pattern.is_empty() {
        return crate::date_time::render(
            pattern,
            [
                now.wYear,
                now.wMonth,
                now.wDay,
                now.wHour,
                now.wMinute,
                now.wSecond,
            ],
        )
        .map_err(io::Error::other);
    }
    let format = |write: &dyn Fn(*mut u16, i32) -> i32| -> io::Result<String> {
        let mut buf = [0u16; 256];
        let len = write(buf.as_mut_ptr(), buf.len() as i32);
        if len == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(String::from_utf16_lossy(&buf[..len as usize - 1]))
    };
    let time = format(&|buf, len| unsafe {
        GetTimeFormatEx(null(), TIME_NOSECONDS, &now, null(), buf, len)
    })?;
    let date = format(&|buf, len| unsafe {
        GetDateFormatEx(null(), DATE_SHORTDATE, &now, null(), buf, len, null())
    })?;
    Ok(format!("{time} {date}"))
}

struct Tab {
    edit: Edit,
    // Direct child of the frame. Pro doesn't need a separate container.
    host: HWND,
    path: Option<PathBuf>,
    untitled: String,
    stamp: Option<Stamp>,
    format: Format,
    baseline: Option<Baseline>,
    view: View,
    source_position: std::cell::Cell<i32>,
    read_position: std::cell::Cell<i32>,
}

/// Rich Edit's modified flag stays set even if Undo returned exactly to
/// the saved text. Keep a bounded, exact baseline for notes, never a hash.
struct Baseline {
    encoding: document::Encoding,
    eol: &'static str,
    length: i32,
    text: Option<String>,
}

impl Baseline {
    fn new(format: &Format, source: String, length: i32) -> Self {
        Self {
            encoding: format.encoding,
            eol: format.eol_name(),
            length,
            text: (source.len() <= 128 * 1024).then_some(source),
        }
    }
}

impl Tab {
    fn destroy(self) {
        unsafe { DestroyWindow(self.host) };
    }

    fn dirty(&self) -> bool {
        (self.path.is_some() && self.stamp.is_none())
            || self.baseline.as_ref().is_none_or(|b| {
                self.format.encoding != b.encoding || self.format.eol_name() != b.eol
            })
            || self.edit.modified()
    }
    fn is_blank(&self) -> bool {
        self.edit.text().is_ok_and(|text| text.trim().is_empty())
    }

    fn check_baseline(&self, history: bool) {
        let Some(baseline) = &self.baseline else {
            return;
        };
        if !self.edit.modified() || self.edit.len() != baseline.length {
            return;
        }
        let equal = if let Some(saved) = &baseline.text {
            self.edit.text().is_ok_and(|text| text == *saved)
        } else if history {
            self.path.as_deref().is_some_and(|path| {
                document::load(path).is_ok_and(|(_, text, stamp)| {
                    Some(stamp) == self.stamp && self.edit.text().is_ok_and(|now| now == text)
                })
            })
        } else {
            false
        };
        if equal {
            self.edit.set_modified(false);
        }
    }
    fn name(&self) -> String {
        if let Some(name) = self.path.as_deref().and_then(Path::file_name) {
            return name.to_string_lossy().into_owned();
        }
        let first = self.edit.first_line();
        if first.is_empty() {
            self.untitled.clone()
        } else {
            first.chars().take(60).collect()
        }
    }
    fn face(&self) -> TabFace {
        let name = self.name();
        let hint = self
            .path
            .as_deref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| self.untitled.clone());
        TabFace {
            editor: self.edit.0,
            name,
            hint,
            dirty: self.dirty(),
        }
    }
    fn suggestion(&self) -> PathBuf {
        if let Some(p) = &self.path {
            return p.clone();
        }
        let clean = self
            .name()
            .replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|', '\t'], " ");
        let clean = clean.trim_matches([' ', '.']);
        let stem = if clean.is_empty() {
            &self.untitled
        } else {
            clean
        };
        PathBuf::from(format!("{stem}.txt"))
    }
}

pub struct Window {
    pub frame: Rc<Frame>,
    // Light owns one buffer per tab. Pro replaces the sole buffer when the
    // selected note changes; it has no tab strip or settings tab.
    tabs: Vec<Tab>,
    library: Option<Library>,
    active: usize,
    index: std::cell::RefCell<TextIndex>,
    syntax: std::cell::RefCell<Option<Syntax>>,
    styled_caret: std::cell::Cell<Option<(i32, RECT)>>,
    scroll_map: std::cell::RefCell<markdown::ScrollMap>,
    tasks: std::cell::RefCell<Vec<(i32, i32, bool)>>,
    // Only tables and images bake the available width into the RTF.
    preview_width_twips: std::cell::Cell<Option<i32>>,
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.frame.hwnd);
        }
    }
}

impl Window {
    pub fn new(settings: Settings, offset: usize) -> io::Result<Self> {
        let mut result = Self::empty(settings, offset, None)?;
        result.add(None, None, false)?;
        Ok(result)
    }
    fn empty(settings: Settings, offset: usize, library: Option<Library>) -> io::Result<Self> {
        let mode = if library.is_some() {
            Mode::Pro
        } else {
            Mode::Light
        };
        let frame = Frame::new(settings, offset, mode)?;
        Ok(Self {
            frame,
            library,
            tabs: Vec::new(),
            active: 0,
            index: std::cell::RefCell::default(),
            syntax: std::cell::RefCell::default(),
            styled_caret: std::cell::Cell::default(),
            scroll_map: std::cell::RefCell::default(),
            tasks: Default::default(),
            preview_width_twips: std::cell::Cell::new(None),
        })
    }
    pub fn mode(&self) -> Mode {
        if self.library.is_some() {
            Mode::Pro
        } else {
            Mode::Light
        }
    }
    pub fn has_document(&self) -> bool {
        self.library
            .as_ref()
            .is_none_or(|l| l.selected.note.is_some())
    }
    pub fn hwnd(&self) -> HWND {
        self.frame.hwnd
    }
    pub fn dirty(&self) -> bool {
        self.tabs.iter().any(Tab::dirty)
    }
    pub fn empty_session(&self) -> bool {
        self.mode() == Mode::Light
            && self.count() == 1
            && self.tabs[0].path.is_none()
            && self.source().len() == 0
            && !self.dirty()
    }
    pub fn count(&self) -> usize {
        self.tabs.len()
    }
    pub fn current(&self) -> usize {
        if self.panel() {
            self.count()
        } else {
            self.active
        }
    }
    pub fn source(&self) -> Edit {
        self.tabs[self.active].edit
    }
    pub fn editor_index(&self, editor: HWND) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.edit.0 == editor)
    }
    pub fn view(&self) -> View {
        self.tabs[self.active].view
    }
    pub fn panel(&self) -> bool {
        self.frame.screen.borrow().panel
    }
    pub fn search(&self) -> Search {
        self.frame.screen.borrow().search
    }
    pub fn target(&self) -> (Edit, bool) {
        let preview = self.frame.preview.get();
        if !preview.is_null() && (self.view() == View::Preview || unsafe { GetFocus() == preview })
        {
            (Edit(preview), true)
        } else {
            (self.source(), false)
        }
    }
    pub fn path_index(&self, path: &Path) -> Option<usize> {
        let compare = document::normalized(path);
        self.tabs.iter().position(|tab| {
            tab.path
                .as_deref()
                .is_some_and(|p| document::normalized(p) == compare)
        })
    }
    pub fn open(&mut self, path: PathBuf) -> io::Result<()> {
        if self.mode() == Mode::Pro {
            return self.import(path);
        }
        let data = match document::load(&path) {
            Ok(loaded) => Some(loaded),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let text=format!("다음 파일이 없습니다.\n\n{}\n\n새 문서로 열까요? 저장하기 전까지 파일을 만들지 않습니다.",path.display());
                if !dialog::confirm(
                    self.hwnd(),
                    "파일을 찾을 수 없습니다",
                    &text,
                    "새 문서로 열기",
                ) {
                    return Ok(());
                }
                None
            }
            Err(error) => return Err(error),
        };
        let reuse = self.tabs.len() == 1
            && self.tabs[0].path.is_none()
            && !self.dirty()
            && self.source().len() == 0;
        self.add(Some(path), data, reuse)
    }
    pub fn blank(&mut self) -> io::Result<()> {
        if self.mode() == Mode::Pro {
            return Ok(());
        }
        self.add(None, None, false)
    }
    fn add(
        &mut self,
        path: Option<PathBuf>,
        data: Option<(Format, String, Stamp)>,
        replace: bool,
    ) -> io::Result<()> {
        let (format, source, stamp) = match data {
            Some((format, s, stamp)) => (format, s, Some(stamp)),
            None => (Format::default(), String::new(), None),
        };
        let tab = self.make_tab(path, format, source, stamp)?;
        let edit = tab.edit;
        self.remember_positions();
        if replace {
            let previous = std::mem::replace(&mut self.tabs[self.active], tab);
            self.frame.set_editor(edit, self.tabs[self.active].host);
            previous.destroy();
        } else {
            self.tabs.push(tab);
            self.active = self.tabs.len() - 1;
        }
        self.refresh(true)?;
        edit.select(0, 0);
        if self.frame.visible() {
            self.frame.focus_body();
        }
        Ok(())
    }
    fn make_tab(
        &self,
        path: Option<PathBuf>,
        format: Format,
        source: String,
        stamp: Option<Stamp>,
    ) -> io::Result<Tab> {
        let cfg = self.frame.screen.borrow().settings;
        let view = cfg.view(self.mode());
        let dark = self.frame.screen.borrow().dark;
        let c = Palette::for_display(&self.frame.screen.borrow());
        let (edit, host) = self.frame.create_editor()?;
        edit.palette(dark, c.paper, c.ink, Some(view.font));
        edit.wrap(view.wrap);
        edit.spacing();
        if let Err(e) = edit.set_source(&source) {
            unsafe { DestroyWindow(host) };
            return Err(e);
        }
        edit.zoom(view.zoom);
        edit.listen();
        let untitled = "제목 없음".to_owned();
        let baseline = Baseline::new(&format, source, edit.len());
        Ok(Tab {
            edit,
            host,
            path,
            untitled,
            stamp,
            format,
            baseline: Some(baseline),
            view: View::Write,
            source_position: std::cell::Cell::new(0),
            read_position: std::cell::Cell::new(0),
        })
    }

    fn title(&self, tab: &TabFace) {
        let dirty = if tab.dirty { "• " } else { "" };
        let app = match self.mode() {
            Mode::Light => "NoteXX Light",
            Mode::Pro => "NoteXX",
        };
        let d = self.frame.screen.borrow();
        let name = if let Some(pro) = d.pro.as_ref().filter(|_| !d.panel) {
            pro.note.as_deref().unwrap_or("노트북")
        } else {
            &tab.name
        };
        let title = wide(&format!("{dirty}{name} — {app}"));
        unsafe {
            SetWindowTextW(self.hwnd(), title.as_ptr());
        }
    }
    fn refresh(&self, reset: bool) -> io::Result<()> {
        self.frame.cancel_preview();
        if self.has_document() && matches!(self.view(), View::Split | View::Preview) {
            self.ensure_preview()?;
        }
        self.sync_editor(false);
        if self.view() != View::Write {
            self.render(reset)?;
        }
        Ok(())
    }
    fn sync_editor(&self, keep_panel: bool) {
        self.index.borrow_mut().invalidate();
        let tab = &self.tabs[self.active];
        self.frame.set_editor(tab.edit, tab.host);
        tab.edit
            .zoom(self.frame.screen.borrow().current_view().zoom);
        let faces: Vec<_> = self.tabs.iter().map(Tab::face).collect();
        self.frame.screen.borrow_mut().panel = keep_panel;
        if !keep_panel {
            self.title(&faces[self.active]);
        }
        {
            let mut screen = self.frame.screen.borrow_mut();
            if let Some(pro) = &mut screen.pro {
                pro.dirty = faces[self.active].dirty;
            } else {
                screen.tabs = faces;
            }
            if screen.settings_open {
                screen.tabs.push(Self::settings_face());
            }
            screen.active = if keep_panel {
                self.count()
            } else {
                self.active
            };
            if !screen.settings_open {
                screen.page = SettingsPage::General;
            }
            screen.view = tab.view;
            screen.eol = tab.format.eol_name();
            screen.encoding = tab.format.encoding.name();
            screen.notice.clear();
            if tab.view == View::Preview || !self.has_document() {
                screen.search = Search::Closed;
            }
        }
        self.frame.reflow();
        self.status();
    }
    pub fn content_changed(&self, child: HWND) {
        let Some(i) = self.editor_index(child) else {
            return;
        };
        self.tabs[i].check_baseline(false);
        let tab = self.tabs[i].face();
        if self.mode() == Mode::Pro {
            let mut d = self.frame.screen.borrow_mut();
            let pro = d.pro.as_mut().unwrap();
            let changed = pro.dirty != tab.dirty;
            pro.dirty = tab.dirty;
            if !tab.dirty {
                pro.failed = false;
            }
            drop(d);
            if self.preview_title() || changed {
                self.title(&tab);
            }
            self.frame.note_changed(tab.dirty);
        } else {
            let changed = self
                .frame
                .screen
                .borrow()
                .tabs
                .get(i)
                .is_none_or(|old| old.name != tab.name || old.dirty != tab.dirty);
            if changed {
                if i == self.active {
                    self.title(&tab);
                }
                self.frame.screen.borrow_mut().tabs[i] = tab;
                self.frame.titlebar();
            }
        }
        if i == self.active {
            self.index.borrow_mut().invalidate();
            self.syntax.take();
            self.tasks.borrow_mut().clear();
            self.status();
            if !self.panel() && self.view() != View::Write {
                if self.view() == View::Styled && self.source().len() <= 32 * 1024 {
                    // The app drains content events before the next WM_PAINT.
                    self.frame.cancel_preview();
                    if self.render(false).is_err() {
                        self.frame.preview_later();
                    }
                } else {
                    self.frame.preview_later();
                }
                if self.view() == View::Styled {
                    self.styled_caret.set(self.source().caret_bounds());
                }
            }
        }
    }
    pub fn cursor_changed(&self) {
        self.status();
        if self.view() == View::Styled && self.frame.composing.get() != self.source().0 {
            let ed = self.source();
            let selection = ed.selection();
            // Rich Edit can leave the last typing caret painted when the
            // next run has a different font. Repaint just its old bounds.
            if let Some((cp, rect)) = self.styled_caret.get() {
                if selection.start != cp || selection.end != cp {
                    self.styled_caret.set(None);
                    unsafe {
                        windows_sys::Win32::Graphics::Gdi::InvalidateRect(ed.0, &rect, 0);
                    }
                }
            }
            if let Some(syntax) = self.syntax.borrow_mut().as_mut() {
                syntax.reveal(ed, selection);
            }
        }
    }
    pub fn status(&self) {
        let ed = self.source();
        let (row, col, selected, count) = self.index.borrow_mut().metrics(ed);
        let mut d = self.frame.screen.borrow_mut();
        d.position = format!("줄 {row}, 열 {col}");
        let columns = self.frame.columns.borrow();
        let rows = columns.count();
        d.count = if rows > 1 && columns.selected() {
            format!("{count}자 · {rows}줄 세로 선택")
        } else if rows > 1 {
            format!("{count}자 · 커서 {rows}개")
        } else if selected > 0 {
            format!("{count}자 중 {selected}자 선택")
        } else {
            format!("{count}자")
        };
        self.frame.status();
    }
    pub fn select(&mut self, i: usize) -> io::Result<()> {
        if i == self.count() && self.frame.screen.borrow().settings_open && !self.panel() {
            return self.toggle_panel();
        }
        if i >= self.count() {
            return Ok(());
        }
        self.remember_positions();
        self.activate(i)
    }
    fn activate(&mut self, i: usize) -> io::Result<()> {
        self.active = i;
        self.refresh(true)?;
        self.focus_and_restore();
        Ok(())
    }
    pub fn reorder(&mut self, from: usize, to: usize) -> io::Result<()> {
        if from >= self.count() || to >= self.count() {
            return Ok(());
        }
        self.remember_positions();
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.activate(to)
    }
    pub fn detach(&mut self, cfg: Settings, offset: usize) -> io::Result<Self> {
        if self.mode() != Mode::Light || self.count() < 2 {
            return Err(io::Error::other("탭이 두 개 이상일 때 이동할 수 있습니다."));
        }
        let mut other = Self::empty(cfg, offset, None)?;
        self.transfer_tab(self.active, &mut other, TabTarget::Insert(0))?;
        Ok(other)
    }

    pub fn transfer_tab(
        &mut self,
        from: usize,
        other: &mut Self,
        target: TabTarget,
    ) -> io::Result<bool> {
        if self.mode() != Mode::Light || from >= self.count() {
            return Ok(false);
        }
        let tab = &self.tabs[from];
        if let TabTarget::Insert(slot) = target {
            if other.mode() != Mode::Light || slot > other.count() {
                return Ok(false);
            }
            if tab
                .path
                .as_deref()
                .and_then(|p| other.path_index(p))
                .is_some()
            {
                return Err(io::Error::other("대상 창에서 이미 열려 있는 파일입니다."));
            }
            other.remember_positions();
        } else if other.mode() != Mode::Pro {
            return Ok(false);
        }

        // Prepare a replacement before committing. Even the last document can
        // leave a Light window, and a failed transfer must leave it untouched.
        self.remember_positions();
        let spare = (self.count() == 1)
            .then(|| self.make_tab(None, Format::default(), String::new(), None))
            .transpose()?;
        let result = match target {
            TabTarget::Insert(_) => {
                // Moving the native control preserves selection and undo/redo.
                if unsafe { SetParent(tab.host, other.hwnd()) }.is_null() {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(true)
                }
            }
            TabTarget::Book(book) => other.receive_tab(tab, Some(book)),
            TabTarget::Notes | TabTarget::OpenPro => other.receive_tab(tab, None),
        };
        if !matches!(result, Ok(true)) {
            if let Some(blank) = spare {
                blank.destroy();
            }
            return result;
        }

        // Both Light frames can now update without any further fallible I/O.
        let moved = self.tabs.remove(from);
        if let Some(blank) = spare {
            self.tabs.push(blank);
        }
        self.active = (self.active - usize::from(from < self.active)).min(self.count() - 1);
        self.sync_editor(self.panel());
        if !self.panel() {
            self.restore_positions();
        }
        if let TabTarget::Insert(slot) = target {
            let reuse = other.empty_session()
                && !other.source().command(EM_CANUNDO)
                && !other.source().command(crate::edit::EM_CANREDO);
            let blank = if reuse {
                Some(std::mem::replace(&mut other.tabs[0], moved))
            } else {
                other.tabs.insert(slot, moved);
                None
            };
            other.active = if reuse { 0 } else { slot };
            other.sync_editor(false);
            if let Some(blank) = blank {
                blank.destroy();
            }
            other.restore_positions();
        } else {
            moved.destroy();
        }
        Ok(true)
    }

    pub fn close_tab(&mut self, i: usize) -> io::Result<bool> {
        if self.mode() == Mode::Pro {
            return Ok(false);
        }
        let panel = self.panel();
        if i == self.count() && self.frame.screen.borrow().settings_open {
            if panel {
                self.toggle_panel()?;
            } else {
                let mut d = self.frame.screen.borrow_mut();
                d.settings_open = false;
                d.page = SettingsPage::General;
                d.tabs.pop();
                drop(d);
                self.frame.reflow();
            }
            return Ok(false);
        }
        if i >= self.count() || !self.confirm_tab(i)? {
            return Ok(false);
        }
        if self.count() == 1 {
            self.add(None, None, true)?;
            if self.frame.screen.borrow().settings_open {
                self.toggle_panel()?;
                return Ok(false);
            }
            return Ok(true);
        }
        self.remember_positions();
        let removed = self.tabs.remove(i);
        let target = if self.active > i {
            self.active - 1
        } else {
            self.active.min(self.count() - 1)
        };
        let result = self.activate(target);
        removed.destroy();
        result?;
        if panel {
            self.toggle_panel()?;
        }
        Ok(false)
    }
    pub fn confirm_all(&mut self) -> io::Result<bool> {
        if self.mode() == Mode::Pro {
            return self.finish_pro();
        }
        for i in 0..self.count() {
            if !self.confirm_tab(i)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
    fn confirm_tab(&mut self, i: usize) -> io::Result<bool> {
        let tab = &self.tabs[i];
        if !tab.dirty() || tab.is_blank() {
            return Ok(true);
        }
        self.select(i)?;
        self.frame.show();
        let text = format!(
            "‘{}’ 문서를 닫습니다. ‘저장 안 함’을 선택하면 변경 내용이 사라집니다.",
            self.tabs[i].name()
        );
        match dialog::message(self.hwnd(), &text, MB_ICONQUESTION | MB_YESNOCANCEL) {
            IDYES => self.save(false),
            IDNO => Ok(true),
            _ => Ok(false),
        }
    }

    pub fn save(&mut self, save_as: bool) -> io::Result<bool> {
        if self.mode() == Mode::Pro {
            return self.save_pro(save_as);
        }
        let tab = &self.tabs[self.active];
        let path = if let Some(p) = tab.path.as_ref().filter(|_| !save_as) {
            p.clone()
        } else {
            let Some(chosen) = dialog::save_as(self.hwnd(), &tab.suggestion(), Mode::Light)? else {
                return Ok(false);
            };
            chosen
        };
        if self.path_index(&path).is_some_and(|i| i != self.active) {
            return Err(io::Error::other(
                "다른 탭에서 열려 있는 파일입니다. 다른 이름을 선택해 주세요.",
            ));
        }
        let stamp = Stamp::of(&path)?;
        if tab.path.as_ref() == Some(&path) && stamp != tab.stamp {
            let text=format!("파일이 다른 곳에서 변경되었거나 삭제되었습니다.\n\n{}\n\n현재 편집한 내용으로 덮어쓸까요?",path.display());
            if !dialog::confirm(self.hwnd(), "파일 변경 확인", &text, "덮어쓰기") {
                return Ok(false);
            }
        }
        self.write_document(path, stamp)?;
        self.refresh(false)?;
        self.frame.notice("저장했습니다.");
        Ok(true)
    }

    fn write_document(
        &mut self,
        path: PathBuf,
        stamp: Option<Stamp>,
    ) -> io::Result<std::fs::Metadata> {
        let tab = &self.tabs[self.active];
        let text = tab.edit.text()?;
        let bytes = tab.format.serialize(&text)?;
        let actual = if self.mode() == Mode::Light {
            document::normalized(&path)
        } else {
            path.clone()
        };
        document::store(&actual, &bytes, stamp)?;
        let metadata = std::fs::metadata(&path).map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                io::Error::other("저장한 파일을 찾을 수 없습니다. 파일 경로를 확인해 주세요.")
            } else {
                e
            }
        })?;
        let tab = &mut self.tabs[self.active];
        tab.stamp = Some(Stamp::new(&metadata)?);
        tab.path = Some(path);
        tab.baseline = Some(Baseline::new(&tab.format, text, tab.edit.len()));
        tab.edit.saved();
        Ok(metadata)
    }

    fn ensure_preview(&self) -> io::Result<()> {
        if self.frame.preview.get().is_null() {
            let preview = Edit::create(self.hwnd(), true)?;
            let d = self.frame.screen.borrow();
            let c = Palette::for_display(&d);
            preview.palette(d.dark, c.paper, c.ink, None);
            preview.zoom(d.current_view().zoom);
            self.frame.set_preview(preview);
        }
        Ok(())
    }
    // Rich Edit may scroll back to the caret when it is hidden or gets a new
    // font. Keep the viewport independent of selection and undo history.
    fn remember_positions(&self) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if self.panel() || !self.has_document() {
            return;
        }
        if tab.view != View::Preview {
            tab.source_position.set(tab.edit.top_character());
        }
        if matches!(tab.view, View::Split | View::Preview) && !self.frame.preview.get().is_null() {
            let pos = Edit(self.frame.preview.get()).top_character();
            tab.read_position.set(pos);
            if tab.view == View::Preview && tab.edit.len() <= PREVIEW_LIMIT {
                tab.source_position
                    .set(self.scroll_map.borrow().source_pos(pos));
            }
        }
    }
    fn restore_positions(&self) {
        if !self.has_document() {
            return;
        }
        let tab = &self.tabs[self.active];
        if tab.view == View::Preview {
            Edit(self.frame.preview.get()).scroll_to(tab.read_position.get());
        } else {
            if tab.edit.top_character() != tab.source_position.get() {
                tab.edit.scroll_to(tab.source_position.get());
            }
            self.scroll();
        }
    }
    fn focus_and_restore(&self) {
        self.frame.focus_body();
        self.restore_positions();
    }
    fn style_source(&self, styled: bool) -> io::Result<()> {
        let ed = self.source();
        let d = self.frame.screen.borrow();
        let colors = Palette::for_display(&d);
        let font = d.current_view().font;
        let hide = d.settings.hide_markdown;
        drop(d);
        let source = if styled {
            Some(if ed.len() <= PREVIEW_LIMIT {
                ed.text()?
            } else {
                String::new()
            })
        } else {
            None
        };
        let width = self.preview_width();
        let mut syntax = source.as_deref().filter(|_| hide).map(Syntax::new);
        ed.style(
            font,
            colors.ink,
            colors.accent,
            source.as_deref().map(|s| (s, width)),
            syntax.as_mut(),
            &mut self.frame.pictures.borrow_mut(),
        )?;
        self.syntax.replace(syntax);
        self.styled_caret.set(None);
        self.preview_width_twips
            .set(self.frame.pictures.borrow().active(ed).then_some(width));
        Ok(())
    }
    fn preview_width(&self) -> i32 {
        let layout = self.frame.layout.borrow();
        let width = if self.view() == View::Styled {
            layout.editor.w
        } else {
            layout.preview.w
        };
        let zoom = self.frame.screen.borrow().current_view().zoom;
        (self.frame.scale.get().dip(width) - 65).max(100) * 1500 / zoom
    }
    pub fn resized(&self) -> io::Result<()> {
        if self.panel() || !self.has_document() || self.view() == View::Write {
            return Ok(());
        }
        // Rich Edit wraps the existing text during WM_SIZE. Restreaming it
        // would also discard the user's preview selection.
        if self
            .preview_width_twips
            .get()
            .is_some_and(|old| old != self.preview_width())
        {
            self.render(false)?;
        } else {
            self.scroll();
        }
        Ok(())
    }
    pub fn render(&self, reset: bool) -> io::Result<()> {
        if self.view() == View::Write || self.panel() || !self.has_document() {
            return Ok(());
        }
        if self.view() == View::Styled {
            if self.frame.composing.get() == self.source().0 {
                return Ok(());
            }
            return self.style_source(true);
        }
        self.ensure_preview()?;
        let twips = self.preview_width();
        let d = self.frame.screen.borrow();
        let dark = d.dark;
        let zoom = d.current_view().zoom;
        let font = d.current_view().font;
        let colors = d
            .applied_accent
            .unwrap_or_else(|| crate::accent::colors(dark));
        drop(d);
        let preview = Edit(self.frame.preview.get());
        let rtf = if self.source().len() > PREVIEW_LIMIT {
            markdown::render_with_font(
                "큰 문서는 미리보기를 생략합니다. 편집 보기에서 원본을 확인하세요.",
                dark,
                twips,
                font,
                colors,
            )
        } else {
            markdown::render_with_font(&self.source().text()?, dark, twips, font, colors)
        };
        let position = if reset {
            self.tabs[self.active].read_position.get()
        } else {
            preview.top_character()
        };
        let units = preview.set_preview(
            &rtf.rtf,
            position,
            font,
            &rtf.tasks,
            &mut self.tasks.borrow_mut(),
        )?;
        self.preview_width_twips
            .set((rtf.has_table || !rtf.images.is_empty()).then_some(twips));
        self.frame
            .pictures
            .replace(Pictures::preview(preview, &units, rtf.images));

        preview.zoom(zoom);
        self.scroll_map.replace(markdown::ScrollMap::build(
            self.source().len(),
            rtf.starts,
            &units,
        ));
        self.scroll();
        Ok(())
    }
    pub fn resize_image(&self, link: &crate::images::Link, width: Option<i32>) -> io::Result<()> {
        let Some(offset) = link.offset else {
            return Ok(());
        };
        let ed = self.source();
        let text = ed.text()?;
        // A delayed preview can outlive an edit. Never replace text at a
        // stale offset, or links that were resolved through a reference.
        if self.view() == View::Write
            || !text
                .get(offset..)
                .and_then(|s| s.strip_prefix(&link.uri))
                .is_some_and(|s| s.starts_with([')', ' ', '\t', '\r']))
        {
            return Ok(());
        }
        let replacement = link.resized(width);
        if replacement == link.uri {
            return Ok(());
        }
        let start = text[..offset].encode_utf16().count() as i32;
        let end = start + link.uri.len() as i32;
        let after = start + replacement.len() as i32;
        let adjust = |p: i32| {
            if p >= end {
                p + after - end
            } else {
                p.min(after)
            }
        };
        let sel = ed.selection();
        let top = ed.top_character();
        let range = crate::edit::Range { start, end };
        if !ed.select_exact(range) {
            ed.select(sel.start, sel.end);
            self.render(false)?;
            return Err(io::Error::other("이미지 링크를 선택할 수 없습니다."));
        }
        ed.replace(&replacement);
        ed.select(adjust(sel.start), adjust(sel.end));
        ed.scroll_to(adjust(top));
        self.content_changed(ed.0);
        if self.view() != View::Styled || ed.len() > 32 * 1024 {
            self.frame.cancel_preview();
            self.render(false)?;
        }
        Ok(())
    }
    pub fn toggle_task(&self, pt: windows_sys::Win32::Foundation::POINT) -> io::Result<()> {
        if self.panel()
            || !self.has_document()
            || !matches!(self.view(), View::Preview | View::Split)
        {
            return Ok(());
        }
        let preview = Edit(self.frame.preview.get());
        if preview.selection().start != preview.selection().end {
            return Ok(());
        }
        let caret = preview.char_at(pt);
        let tasks = self.tasks.borrow();
        let first = tasks.partition_point(|t| t.0 < caret - 1);
        let found = tasks[first..]
            .iter()
            .take_while(|t| t.0 <= caret)
            .copied()
            .find(|&(cp, _, _)| {
                let a = preview.point(cp);
                let b = preview.point(cp + 1);
                pt.x >= a.x && pt.x < b.x && pt.y >= a.y && pt.y < a.y + (b.x - a.x) * 3 / 2
            });
        drop(tasks);
        if let Some((_, pos, done)) = found {
            let ed = self.source();
            let units = ed.units(false)?;
            if pos < 1
                || !matches!(
                    units.get(pos as usize - 1..=pos as usize + 1),
                    Some([91, 32 | 88 | 120, 93])
                )
            {
                return Ok(());
            }
            let sel = ed.selection();
            let top = ed.top_character();
            ed.select(pos, pos + 1);
            ed.replace(if done { " " } else { "x" });
            ed.select(sel.start, sel.end);
            ed.scroll_to(top);
            self.content_changed(ed.0);
            self.render(false)?;
        }
        Ok(())
    }
    pub fn scroll(&self) {
        if self.view() == View::Split && !self.panel() && !self.frame.preview.get().is_null() {
            self.source()
                .sync_scroll(Edit(self.frame.preview.get()), &self.scroll_map.borrow());
        }
    }
    pub fn set_view(&mut self, view: View) -> io::Result<()> {
        if self.mode() != Mode::Pro || !self.has_document() {
            return Ok(());
        }
        self.remember_positions();
        if matches!(view, View::Split | View::Preview) {
            self.ensure_preview()?;
        }
        self.frame.cancel_image_drag();
        let tab = &mut self.tabs[self.active];
        let from_write = matches!(tab.view, View::Write | View::Styled);
        if tab.view == View::Styled && view != View::Styled {
            self.style_source(false)?;
        }
        if view == View::Write {
            self.frame.pictures.replace(Default::default());
        }
        let tab = &mut self.tabs[self.active];
        tab.view = view;
        self.refresh(true)?;
        if from_write && view == View::Preview {
            let tab = &self.tabs[self.active];
            tab.read_position.set(
                self.scroll_map
                    .borrow()
                    .preview_pos(tab.source_position.get()),
            );
        }
        self.focus_and_restore();
        Ok(())
    }

    pub fn quick_zoom(&self, zoom: i32) {
        let mode = self.mode();
        self.frame
            .screen
            .borrow_mut()
            .settings
            .update_view(Some(mode), |v| v.zoom = zoom);
        if self.panel() {
            return;
        }
        if self.view() != View::Preview {
            self.frame.zoom_editor(self.source(), zoom);
        }
        if self.view() == View::Styled && self.preview_width_twips.get().is_some() {
            self.frame.preview_later();
        }
        if matches!(self.view(), View::Split | View::Preview) && !self.frame.preview.get().is_null()
        {
            self.frame.zoom_editor(Edit(self.frame.preview.get()), zoom);
            // Table tab stops and image sizes depend on the available width in twips.
            if self.preview_width_twips.get().is_some() {
                self.frame.preview_later();
            }
        }
        self.frame.status();
    }

    pub fn preferences(&self, cfg: Settings, dark: bool) -> io::Result<()> {
        self.remember_positions();
        let mut d = self.frame.screen.borrow_mut();
        let hide_changed = d.settings.hide_markdown != cfg.hide_markdown;
        let old = d.current_view();
        let view = cfg.view(d.mode());
        let theme_changed = d.dark != dark;
        let accent = Some(crate::accent::resolve(view.accent, view.custom_color, dark));
        let accent_changed = d.applied_accent != accent;
        d.applied_accent = accent;
        d.settings = cfg;
        d.dark = dark;
        let palette = Palette::for_display(&d);
        drop(d);
        for tab in &self.tabs {
            if theme_changed || old.font != view.font {
                tab.edit
                    .palette(dark, palette.paper, palette.ink, Some(view.font));
            }
            if view.wrap != old.wrap {
                tab.edit.wrap(view.wrap);
            }
            if view.zoom != old.zoom {
                tab.edit.zoom(view.zoom);
            }
        }
        if !self.frame.preview.get().is_null() {
            let preview = Edit(self.frame.preview.get());
            if theme_changed {
                preview.palette(dark, palette.paper, palette.ink, None);
            }
            if view.zoom != old.zoom {
                preview.zoom(view.zoom);
            }
        }
        if theme_changed || accent_changed {
            self.frame.theme();
        }
        self.frame.reflow();
        if theme_changed
            || accent_changed
            || old.font != view.font
            || old.zoom != view.zoom
            || (hide_changed && self.view() == View::Styled)
        {
            self.render(false)?;
        }
        if !self.panel() {
            self.restore_positions();
        }
        self.status();
        Ok(())
    }
    fn show_settings_page(&self, page: SettingsPage) {
        self.frame.screen.borrow_mut().page = page;
        self.frame.focus_body();
        self.frame.reflow();
    }
    fn settings_face() -> TabFace {
        TabFace {
            name: "설정".into(),
            hint: "설정".into(),
            ..Default::default()
        }
    }
    pub fn toggle_panel(&self) -> io::Result<()> {
        if self.panel() {
            self.frame.screen.borrow_mut().settings_open = false;
            self.refresh(true)?;
            self.focus_and_restore();
        } else {
            self.remember_positions();
            let alias = alias::active().unwrap_or(false);
            let legacy = !alias && alias::legacy_active().unwrap_or(false);
            let mut d = self.frame.screen.borrow_mut();
            if d.pro.is_none() && !d.settings_open {
                d.tabs.push(Self::settings_face());
                d.settings_open = true;
            }
            if d.pro.is_none() {
                d.active = self.count();
            }
            d.panel = true;
            d.notexx_alias = alias::notexx_active().unwrap_or(false);
            d.alias = alias;
            d.legacy_alias = legacy;
            d.search = Search::Closed;
            drop(d);
            self.title(&Self::settings_face());
            self.frame.reflow();
            self.frame.focus_body();
        }
        Ok(())
    }
    pub fn remember_size(&self, settings: &mut Settings) {
        unsafe {
            if IsZoomed(self.hwnd()) != 0 || IsIconic(self.hwnd()) != 0 {
                return;
            }
            let mut bounds = RECT::default();
            if GetWindowRect(self.hwnd(), &mut bounds) != 0 {
                let s = self.frame.scale.get();
                let width = s.dip(bounds.right - bounds.left);
                let height = s.dip(bounds.bottom - bounds.top);
                match self.mode() {
                    Mode::Light => {
                        settings.width = width;
                        settings.height = height;
                    }
                    Mode::Pro => {
                        settings.pro_width = width;
                        settings.pro_height = height;
                    }
                }
            }
        }
    }
}

fn field_text(hwnd: HWND) -> String {
    unsafe {
        let mut buf = vec![0u16; GetWindowTextLengthW(hwnd).max(0) as usize + 1];
        let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..len.max(0) as usize])
    }
}

impl Window {
    fn search_editor(&self) -> Edit {
        if self.view() == View::Preview {
            Edit(self.frame.preview.get())
        } else {
            self.source()
        }
    }
    fn show_search(&mut self, search: Search) -> io::Result<()> {
        if self.view() == View::Preview && search == Search::Replace {
            self.set_view(View::Split)?;
        }
        let old = self.search();
        let search = if old == Search::Replace && search == Search::Replace {
            Search::Find
        } else {
            search
        };
        self.frame.screen.borrow_mut().search = search;
        if old == Search::Closed {
            self.frame.screen.borrow_mut().search_bottom = false;
        }
        self.frame.arrange_search();
        if search == Search::Closed {
            self.frame.focus_body();
            self.frame.screen.borrow_mut().notice.clear();
            self.frame.status();
        } else {
            let query = self.frame.query;
            if old == Search::Closed {
                let r = self.search_editor().selection();
                if r.end > r.start && r.end - r.start < 8192 {
                    let s = self.search_editor().selected()?;
                    if !s.contains('\r') {
                        unsafe {
                            SetWindowTextW(query, wide(&s).as_ptr());
                        }
                    }
                }
            }
            unsafe {
                SetFocus(query);
                SendMessageW(query, EM_SETSEL, 0, -1);
            }
        }
        Ok(())
    }
    pub fn field_tab(&self) {
        let query = self.frame.query;
        let replacement = self.frame.replacement;
        let focus = unsafe { GetFocus() };
        let next = if focus == query && self.search() == Search::Replace {
            replacement
        } else if focus == query || focus == replacement {
            self.search_editor().0
        } else {
            query
        };
        unsafe {
            SetFocus(next);
            if next == query || next == replacement {
                SendMessageW(next, EM_SETSEL, 0, -1);
            }
        }
    }
    fn search_command(&mut self, cmd: Cmd) -> io::Result<()> {
        let query = field_text(self.frame.query);
        if query.is_empty() {
            return self.show_search(Search::Find);
        }
        if self.view() == View::Preview && !matches!(cmd, Cmd::Find(_)) {
            self.set_view(View::Split)?;
        }
        let case = self.frame.screen.borrow().match_case;
        let to = field_text(self.frame.replacement);
        let ed = self.search_editor();
        let found = match cmd {
            Cmd::Find(back) => ed.find(&query, back, case),
            Cmd::ReplaceOne => ed.replace_one(&query, &to, case),
            Cmd::ReplaceAll => {
                let n = ed.replace_all(&query, &to, case)?;
                if n != 0 {
                    self.frame.notice(format!("{n}개 항목을 바꿨습니다."));
                }
                n > 0
            }
            _ => false,
        };
        if found && self.search() != Search::Closed {
            let mut pt = windows_sys::Win32::Foundation::POINT::default();
            unsafe {
                SendMessageW(
                    ed.0,
                    WM_USER + 38,
                    (&mut pt as *mut _) as usize,
                    ed.selection().end as isize,
                );
                windows_sys::Win32::Graphics::Gdi::MapWindowPoints(ed.0, self.hwnd(), &mut pt, 1);
            }
            let card = self.frame.layout.borrow().overlay;
            if pt.x >= card.x
                && pt.y >= card.y - self.frame.scale.get().px(26)
                && pt.y < card.bottom()
            {
                let mut d = self.frame.screen.borrow_mut();
                d.search_bottom = !d.search_bottom;
                drop(d);
                self.frame.arrange_search();
            }
        }
        if !found {
            self.frame.notice("일치하는 내용이 없습니다.");
        }
        Ok(())
    }
    pub fn edit_command(&mut self, cmd: Cmd) -> io::Result<()> {
        if !cmd.allowed(self.mode()) || (cmd.needs_document() && !self.has_document()) {
            return Ok(());
        }
        let (target, read_only) = self.target();
        match cmd {
            Cmd::Library(action) => self.library_command(action)?,
            Cmd::Save | Cmd::SaveAs => {
                self.save(cmd == Cmd::SaveAs)?;
            }
            Cmd::View(view) => self.set_view(view)?,
            Cmd::Settings(page) if self.panel() => {
                if page == SettingsPage::Associations && self.frame.screen.borrow().page != page {
                    let selected = crate::associations::registered()?;
                    self.frame.screen.borrow_mut().extensions = selected;
                }
                self.show_settings_page(page)
            }
            Cmd::ToggleExtension(index) => {
                let mut d = self.frame.screen.borrow_mut();
                if d.panel && d.page == SettingsPage::Associations {
                    if let Some(i) = index {
                        d.extensions[i] = !d.extensions[i];
                    } else {
                        let select = d.extensions.contains(&false);
                        d.extensions.fill(select);
                    }
                    drop(d);
                    self.frame.invalidate();
                }
            }
            Cmd::Back if self.frame.screen.borrow().page == SettingsPage::Fonts => {
                self.show_settings_page(SettingsPage::View)
            }
            Cmd::Panel if self.panel() => (),
            Cmd::Panel | Cmd::Back => self.toggle_panel()?,
            Cmd::Tab(i) => self.select(i)?,
            Cmd::MoveTab(a, b) => self.reorder(a, b)?,
            Cmd::Cycle(back) => {
                let count = self.count() + usize::from(self.frame.screen.borrow().settings_open);
                self.select((self.current() + if back { count - 1 } else { 1 }) % count)?;
            }
            Cmd::Mark(mark) => {
                if self.view() == View::Preview {
                    self.set_view(View::Split)?;
                }
                self.frame.focus_body();
                self.source().format(mark)?;
                self.content_changed(self.source().0);
            }
            Cmd::Encoding(enc) => {
                let tab = &mut self.tabs[self.active];
                if tab.format.encoding != enc {
                    tab.format.encoding = enc;
                    self.refresh(false)?;
                }
            }
            Cmd::Eol(eol) => {
                let tab = &mut self.tabs[self.active];
                if tab.format.eol_name() != eol.name() {
                    tab.format.set_eol(eol);
                    self.refresh(false)?;
                }
            }
            Cmd::Search(search) => self.show_search(search)?,
            Cmd::MatchCase => {
                let mut d = self.frame.screen.borrow_mut();
                d.match_case = !d.match_case;
                drop(d);
                self.frame.invalidate();
            }
            Cmd::Find(_) | Cmd::ReplaceOne | Cmd::ReplaceAll => self.search_command(cmd)?,
            Cmd::Copy => {
                target.command(WM_COPY);
            }
            Cmd::SelectAll => target.select(0, -1),
            Cmd::InsertDateTime if !read_only => {
                let text = current_date_time(self.frame.screen.borrow().settings.date_format())?;
                target.replace(&text);
                self.content_changed(target.0);
            }
            Cmd::Paste if !read_only => {
                if self.mode() == Mode::Pro && crate::images::available() {
                    let link = crate::images::paste(self.hwnd())?;
                    target.replace(&link);
                    self.content_changed(target.0);
                    if self.view() != View::Styled {
                        self.set_view(View::Split)?;
                    }
                } else {
                    target.paste_text();
                }
            }
            Cmd::Undo | Cmd::Redo if read_only => {
                self.source()
                    .command(if cmd == Cmd::Undo { EM_UNDO } else { EM_REDO });
                self.tabs[self.active].check_baseline(true);
                self.content_changed(self.source().0);
                self.render(false)?;
            }
            Cmd::Cut | Cmd::Undo | Cmd::Redo | Cmd::Delete if !read_only => {
                target.command(match cmd {
                    Cmd::Cut => WM_CUT,
                    Cmd::Undo => EM_UNDO,
                    Cmd::Redo => EM_REDO,
                    _ => WM_CLEAR,
                });
                if matches!(cmd, Cmd::Undo | Cmd::Redo) {
                    self.tabs[self.active].check_baseline(true);
                }
            }
            Cmd::Maximize => unsafe {
                let h = self.hwnd();
                ShowWindow(
                    h,
                    if IsZoomed(h) != 0 {
                        SW_RESTORE
                    } else {
                        SW_MAXIMIZE
                    },
                );
            },
            Cmd::Minimize => unsafe {
                ShowWindow(self.hwnd(), SW_MINIMIZE);
            },
            _ => (),
        }
        if matches!(cmd, Cmd::Encoding(_) | Cmd::Eol(_)) && self.mode() == Mode::Pro {
            self.frame.note_changed(self.dirty());
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn init_ui() {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| {
            crate::edit::load_library().unwrap();
            crate::frame::register().unwrap();
        });
    }

    pub(crate) fn test_window() -> Window {
        init_ui();
        Window::new(Settings::default(), 0).unwrap()
    }

    pub(crate) fn test_pro() -> (crate::notebook::tests::Scratch, Window) {
        init_ui();
        let data = crate::notebook::tests::Scratch::new();
        let (library, _) = Library::open(&data.0).unwrap();
        library.create_note("첫 노트", "", false).unwrap();
        let mut window = Window::new_pro(Settings::default(), 0, &data.0).unwrap();
        window.set_view(View::Write).unwrap();
        (data, window)
    }

    #[test]
    fn inserting_date_time_replaces_selection_and_undo_restores_it() {
        let _guard = crate::edit::test_ui();
        let mut w = test_window();
        let ed = w.source();
        ed.replace("앞선택뒤");
        ed.select(1, 3);
        w.edit_command(Cmd::InsertDateTime).unwrap();
        let text = ed.text().unwrap();
        assert!(text.starts_with('앞') && text.ends_with('뒤') && text.contains(' '));
        w.edit_command(Cmd::Undo).unwrap();
        assert_eq!(ed.text().unwrap(), "앞선택뒤");
        w.frame
            .screen
            .borrow_mut()
            .settings
            .set_date_format("YYYYMMDD")
            .unwrap();
        ed.select(0, -1);
        w.edit_command(Cmd::InsertDateTime).unwrap();
        let date = ed.text().unwrap();
        assert_eq!(date.len(), 8);
        assert!(date.bytes().all(|c| c.is_ascii_digit()));
    }

    #[test]
    fn closing_a_blank_modified_background_tab_keeps_the_active_text() {
        let _guard = crate::edit::test_ui();
        let mut w = test_window();
        w.source().replace("남길 내용");
        w.blank().unwrap();
        let edit = w.source();
        assert!(w.tabs[1].is_blank());
        edit.replace(" \r임시\t");
        assert!(!w.tabs[1].is_blank());
        edit.select(0, edit.len());
        edit.replace(" \t\r\u{3000}\r");
        w.select(0).unwrap();
        edit.set_modified(true);
        assert!(!w.close_tab(1).unwrap());
        assert_eq!(w.count(), 1);
        assert_eq!(w.source().text().unwrap(), "남길 내용");
    }

    #[test]
    fn extension_selection_toggles_individually_and_as_a_group() {
        let _guard = crate::edit::test_ui();
        let mut w = test_window();
        w.toggle_panel().unwrap();
        w.edit_command(Cmd::Settings(SettingsPage::Associations))
            .unwrap();
        w.frame.screen.borrow_mut().extensions.fill(false);
        w.edit_command(Cmd::ToggleExtension(Some(2))).unwrap();
        assert_eq!(
            w.frame.screen.borrow().extensions,
            [false, false, true, false, false, false, false]
        );
        w.edit_command(Cmd::ToggleExtension(None)).unwrap();
        assert!(!w.frame.screen.borrow().extensions.contains(&false));
        w.edit_command(Cmd::ToggleExtension(None)).unwrap();
        assert!(!w.frame.screen.borrow().extensions.contains(&true));
    }
    #[test]
    fn settings_navigation_returns_from_fonts_to_view() {
        let _guard = crate::edit::test_ui();
        let mut w = test_window();
        w.toggle_panel().unwrap();
        assert_eq!(w.frame.screen.borrow().page, SettingsPage::General);
        for page in [SettingsPage::Info, SettingsPage::View, SettingsPage::Fonts] {
            w.edit_command(Cmd::Settings(page)).unwrap();
            assert_eq!(w.frame.screen.borrow().page, page);
        }
        w.edit_command(Cmd::Back).unwrap();
        assert!(w.panel());
        assert_eq!(w.frame.screen.borrow().page, SettingsPage::View);
        w.edit_command(Cmd::Back).unwrap();
        assert!(!w.panel());
    }
    #[test]
    fn settings_tab_and_plain_title() {
        let _guard = crate::edit::test_ui();
        let mut w = test_window();
        w.blank().unwrap();
        assert!(w
            .frame
            .screen
            .borrow()
            .tabs
            .iter()
            .all(|t| t.name == "제목 없음"));
        w.toggle_panel().unwrap();
        assert_eq!(w.current(), 2);
        w.select(0).unwrap();
        assert_eq!(w.frame.screen.borrow().tabs.len(), 3);
        w.edit_command(Cmd::Cycle(true)).unwrap();
        assert!(w.panel());
        assert!(!w.close_tab(2).unwrap());
        assert_eq!(w.current(), 0);
        assert_eq!(w.frame.screen.borrow().tabs.len(), 2);
    }
    #[test]
    fn resize_preserves_preview_selection_and_reflows_tables_only_at_new_widths() {
        let _guard = crate::edit::test_ui();
        let (_data, mut w) = test_pro();
        w.source().replace("일반 본문");
        w.set_view(View::Split).unwrap();
        let preview = Edit(w.frame.preview.get());
        let resize = |split| {
            w.frame.screen.borrow_mut().split = split;
            w.frame.reflow();
            w.resized().unwrap();
        };
        preview.select(0, 2);
        resize(350);
        assert_eq!(preview.selected().unwrap(), "일반");

        w.source().replace("\r\r|A|B|\r|-|-|\r|1|2|");
        w.render(false).unwrap();
        let original = w.preview_width_twips.get().unwrap();
        preview.select(0, 2);
        resize(350);
        assert_eq!(preview.selected().unwrap(), "일반");
        resize(600);
        assert_ne!(w.preview_width(), original);
        assert_eq!(w.preview_width_twips.get(), Some(w.preview_width()));
    }

    #[test]
    fn styled_syntax_follows_the_current_paragraph_without_editing_source() {
        let _guard = crate::edit::test_ui();
        let (_data, mut w) = test_pro();
        let ed = w.source();
        let text = "# 제목 💡\r**강조**와 [링크](url)\r\r`# 코드`\r\r```\r# 원문\r```";
        ed.replace(text);
        ed.saved();
        ed.select(2, 2);
        w.set_view(View::Styled).unwrap();
        let visible = |s: &str, n: i32| {
            let pos = text[..text.find(s).unwrap()].encode_utf16().count() as i32;
            ed.point(pos + n).x > ed.point(pos).x
        };
        assert!(visible("**", 2));
        let mut cfg = w.frame.screen.borrow().settings;
        cfg.hide_markdown = true;
        w.preferences(cfg, cfg.pro.theme.dark()).unwrap();
        assert!(visible("# 제목", 2));
        assert!(!visible("**", 2));
        assert!(!visible("](url)", 6));
        assert!(visible("링크", 2));
        assert!(visible("# 코드", 2));
        assert!(visible("# 원문", 2));
        assert!(ed.find("url", false, false));
        assert_eq!(ed.selected().unwrap(), "url");
        w.cursor_changed();
        assert!(!visible("# 제목", 2));
        assert!(visible("**", 2));
        assert!(visible("](url)", 6));
        assert!(!ed.modified());
        assert_eq!(ed.text().unwrap(), text);
        ed.select(10, 10);
        ed.replace("한");
        w.content_changed(ed.0);
        w.edit_command(Cmd::Undo).unwrap();
        w.content_changed(ed.0);
        assert_eq!(ed.text().unwrap(), text);
        w.set_view(View::Write).unwrap();
        assert!(visible("# 제목", 2));
        assert!(visible("**", 2));
    }

    #[test]
    fn styled_caret_moves_from_edited_plain_text_to_heading() {
        use windows_sys::Win32::{Foundation::POINT, Graphics::Gdi::*};
        let _guard = crate::edit::test_ui();
        for hide in [false, true] {
            let (_data, mut w) = test_pro();
            let ed = w.source();
            ed.replace("일반\r# 제목");
            ed.select(2, 2);
            let mut cfg = w.frame.screen.borrow().settings;
            cfg.hide_markdown = hide;
            w.preferences(cfg, false).unwrap();
            w.set_view(View::Styled).unwrap();
            unsafe {
                let h = w.hwnd();
                SetWindowLongW(
                    h,
                    GWL_EXSTYLE,
                    (WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) as i32,
                );
                SetLayeredWindowAttributes(h, 0, 0, LWA_ALPHA);
                ShowWindow(h, SW_SHOWNOACTIVATE);
                SetFocus(ed.0);
                UpdateWindow(ed.0);
                SendMessageW(ed.0, WM_CHAR, 'x' as usize, 1);
                w.content_changed(ed.0);
                w.cursor_changed();
                UpdateWindow(ed.0);
                let old = ed.point(3);
                let dest = ed.point(7);
                let lp = ((dest.y + 8) << 16 | dest.x) as isize;
                SendMessageW(ed.0, WM_LBUTTONDOWN, 1, lp);
                UpdateWindow(ed.0);
                // Simulate a leftover caret pixel independently of blink timing.
                let dc = GetDC(ed.0);
                let paper = GetPixel(dc, old.x + 8, old.y + 5);
                let mark = SetPixel(dc, old.x, old.y + 5, paper ^ 0xffffff);
                ReleaseDC(ed.0, dc);
                assert_eq!(mark, paper ^ 0xffffff);
                w.cursor_changed();
                SendMessageW(ed.0, WM_LBUTTONUP, 0, lp);
                UpdateWindow(ed.0);
                let dc = GetDC(ed.0);
                let cleared = GetPixel(dc, old.x, old.y + 5);
                ReleaseDC(ed.0, dc);
                assert_eq!(cleared, paper);
                let mut caret = POINT::default();
                assert_ne!(GetCaretPos(&mut caret), 0);
                assert_eq!(ed.selection().start, 7);
                let expected = ed.point(7);
                assert_eq!((caret.x, caret.y), (expected.x, expected.y));
                assert_eq!(ed.text().unwrap(), "일반x\r# 제목");
            }
        }
    }

    #[test]
    fn styled_keyboard_navigation_reveals_hidden_delimiters() {
        let _guard = crate::edit::test_ui();
        let (_data, mut w) = test_pro();
        let ed = w.source();
        let text = "시작\r# 제목\r**강조**\r끝";
        ed.replace(text);
        ed.select(0, 0);
        let mut cfg = w.frame.screen.borrow().settings;
        cfg.hide_markdown = true;
        w.preferences(cfg, false).unwrap();
        w.set_view(View::Styled).unwrap();
        let down = || {
            unsafe {
                SendMessageW(ed.0, WM_KEYDOWN, 40, 1);
            }
            w.cursor_changed();
        };
        assert_eq!(ed.point(3).x, ed.point(5).x);
        down();
        assert!(ed.point(3).x < ed.point(5).x);
        down();
        assert_eq!(ed.point(3).x, ed.point(5).x);
        assert!(ed.point(8).x < ed.point(10).x);
        assert_eq!(ed.text().unwrap(), text);
        ed.select(0, -1);
        w.cursor_changed();
        ed.replace("바꿈");
        w.content_changed(ed.0);
        w.set_view(View::Write).unwrap();
        w.edit_command(Cmd::Undo).unwrap();
        w.content_changed(ed.0);
        assert_eq!(ed.text().unwrap(), text);
        assert!(ed.point(3).x < ed.point(5).x);
    }

    #[test]
    fn styled_source_and_task_clicks() {
        let _guard = crate::edit::test_ui();
        let (_data, mut w) = test_pro();
        let ed = w.source();
        let original = "# 제목 📓\r\r☐ **가**\r\r- [ ] 첫 항목\r- [x] 둘째";
        ed.replace(original);
        ed.saved();
        ed.select(2, 4);
        w.set_view(View::Styled).unwrap();
        assert_eq!(ed.selected().unwrap(), "제목");
        assert!(ed.test_font(true).1 > 260);
        assert_eq!(ed.test_font(true).2 & 1, 1);
        assert_eq!(ed.text().unwrap(), original);
        assert!(!ed.modified());
        ed.replace("수정");
        w.render(false).unwrap();
        w.edit_command(Cmd::Undo).unwrap();
        assert_eq!(ed.text().unwrap(), original);
        w.set_view(View::Preview).unwrap();
        assert_eq!(ed.test_font(true).1, 260);
        assert_eq!(w.tasks.borrow().len(), 2);
        let preview = Edit(w.frame.preview.get());
        for i in [0, 1] {
            let cp = w.tasks.borrow()[i].0;
            let mut point = preview.point(cp);
            point.x += 2;
            point.y += 3;
            w.toggle_task(point).unwrap();
        }
        assert_eq!(
            ed.text().unwrap(),
            original
                .replace("[ ] 첫", "[x] 첫")
                .replace("[x] 둘", "[ ] 둘")
        );
        w.edit_command(Cmd::Undo).unwrap();
        w.edit_command(Cmd::Undo).unwrap();
        assert_eq!(ed.text().unwrap(), original);
    }

    #[test]
    fn styled_typing_keeps_font_across_refresh_and_composition() {
        let _guard = crate::edit::test_ui();
        let (_data, mut w) = test_pro();
        let ed = w.source();
        w.set_view(View::Styled).unwrap();
        let type_text = |s: &str| {
            for c in s.encode_utf16() {
                unsafe {
                    SendMessageW(ed.0, WM_CHAR, c as usize, 1);
                }
                w.content_changed(ed.0);
            }
        };
        type_text("# 제목");
        assert_eq!(ed.test_font(true), ("Consolas".into(), 440, 1));
        unsafe {
            SendMessageW(ed.0, WM_KEYDOWN, 13, 1);
        }
        w.content_changed(ed.0);
        type_text("본문 **bold**");
        assert_eq!(ed.test_font(true), ("Consolas".into(), 260, 0));
        for ch in "한글Ab".encode_utf16() {
            unsafe {
                SendMessageW(ed.0, WM_CHAR, ch as usize, 1);
            }
            let pos = ed.selection();
            let immediately = ed.test_font(true);
            w.content_changed(ed.0);
            assert_eq!(ed.selection(), pos);
            assert_eq!(immediately, ed.test_font(true));
            assert_eq!(immediately, ("Consolas".into(), 260, 0));
        }
        w.frame.composing.set(ed.0);
        ed.replace("\r# 조합");
        let before = ed.test_font(true);
        w.content_changed(ed.0);
        w.render(false).unwrap();
        assert_eq!(ed.test_font(true), before);
        w.frame.composing.set(std::ptr::null_mut());
        w.content_changed(ed.0);
        assert_eq!(ed.test_font(true), ("Consolas".into(), 440, 1));
        assert_eq!(ed.text().unwrap(), "# 제목\r본문 **bold**한글Ab\r# 조합");
    }

    #[test]
    fn matching_font_runs_in_source_and_preview() {
        use crate::font::{family, Font, Style};
        let _guard = crate::edit::test_ui();
        let (_data, mut w) = test_pro();
        let ed = w.source();
        ed.replace("# 제목 Title\r\r한글 Plain **Strong** `Code`\r\r```\rBlock\r```");
        for name in ["Consolas", "맑은 고딕", "Segoe UI"] {
            let font = Font {
                face: family(name).unwrap(),
                size: 15,
                style: Style::Italic,
            };
            let cfg = Settings {
                pro: crate::settings::ViewSettings {
                    font,
                    ..Default::default()
                },
                ..Default::default()
            };
            w.preferences(cfg, false).unwrap();
            w.set_view(View::Styled).unwrap();
            let inspect = |editor: Edit, needle: &str| {
                let text = editor.text().unwrap();
                let pos = text[..text.find(needle).unwrap()].encode_utf16().count() as i32;
                editor.select(pos, pos + needle.encode_utf16().count() as i32);
                assert_eq!(editor.selected().unwrap(), needle);
                editor.test_font(true)
            };
            let runs = ["제목", "Title", "한글", "Plain", "Strong", "Code", "Block"];
            let styled = runs.map(|word| inspect(ed, word));
            w.set_view(View::Split).unwrap();
            let preview = Edit(w.frame.preview.get());

            for (i, word) in runs.iter().enumerate() {
                let expected = (
                    name.to_string(),
                    if i < 2 { 510 } else { 300 },
                    if i < 2 || i == 4 { 3 } else { 2 },
                );
                assert_eq!(styled[i], expected, "styled {word}");
                assert_eq!(inspect(preview, word), expected, "preview {word}");
            }
        }
    }

    #[test]
    fn changing_editor_font_preserves_light_tabs_and_pro_preview() {
        use crate::font::{family, Font, Style};
        let _guard = crate::edit::test_ui();
        let mut w = test_window();
        let first = w.source();
        first.replace("원본");
        first.saved();
        first.select(0, 2);
        w.blank().unwrap();
        let second = w.source();
        second.replace("# NoteXX");
        second.replace(" 본문");
        second.select(2, 8);
        let (_data, mut pro) = test_pro();
        pro.source().replace("# NoteXX 본문");
        pro.set_view(View::Split).unwrap();
        let preview = Edit(pro.frame.preview.get());
        assert_eq!(preview.font_for_test().0, "Consolas");
        let view = crate::settings::ViewSettings {
            font: Font {
                face: family("Segoe UI").unwrap(),
                size: 21,
                style: Style::BoldItalic,
            },
            ..Default::default()
        };
        let mut cfg = Settings::default();
        cfg.update_view(Some(Mode::Pro), |v| *v = view);
        w.preferences(cfg, cfg.light.theme.dark()).unwrap();
        pro.preferences(cfg, cfg.pro.theme.dark()).unwrap();
        assert_eq!(first.font_for_test().0, "Consolas");
        assert_eq!(pro.source().font_for_test().0, "Segoe UI");
        let cfg = Settings {
            light: view,
            pro: view,
            ..Default::default()
        };
        w.preferences(cfg, cfg.light.theme.dark()).unwrap();
        pro.preferences(cfg, cfg.pro.theme.dark()).unwrap();
        for ed in [first, second, pro.source()] {
            assert_eq!(ed.font_for_test(), ("Segoe UI".to_owned(), 420, 3));
        }
        preview.select(0, 6);
        assert_eq!(preview.test_font(true), ("Segoe UI".to_owned(), 710, 3));
        assert_eq!(first.selected().unwrap(), "원본");
        assert!(!first.modified());
        assert_eq!(second.selected().unwrap(), "NoteXX");
        assert!(second.modified());
        w.edit_command(Cmd::Undo).unwrap();
        assert_eq!(second.text().unwrap(), "# NoteXX");
        w.blank().unwrap();
        assert_eq!(w.source().font_for_test(), ("Segoe UI".to_owned(), 420, 3));
        assert!(!w.source().modified());
        w.preferences(Settings::default(), cfg.light.theme.dark())
            .unwrap();
        for ed in [first, second, w.source()] {
            assert_eq!(ed.font_for_test(), ("Consolas".to_owned(), 260, 0));
        }
    }

    #[test]
    fn preview_search_keeps_pane_and_finds_rendered_text() {
        let _guard = crate::edit::test_ui();
        let (_data, mut w) = test_pro();
        w.source().replace("# Hello **NoteXX**");
        w.set_view(View::Preview).unwrap();
        let rect = w.frame.layout.borrow().preview;
        w.show_search(Search::Find).unwrap();
        unsafe {
            SetWindowTextW(w.frame.query, wide("Hello NoteXX").as_ptr());
        }
        w.search_command(Cmd::Find(false)).unwrap();
        assert_eq!(w.view(), View::Preview);
        assert_eq!(w.search_editor().selected().unwrap(), "Hello NoteXX");
        assert_eq!(w.frame.layout.borrow().preview, rect);
        w.show_search(Search::Closed).unwrap();
        assert_eq!(w.view(), View::Preview);
    }
    #[test]
    fn fixed_margins_across_native_zoom_and_search() {
        use windows_sys::Win32::{Foundation::POINT, UI::Controls::EM_GETRECT};
        let _guard = crate::edit::test_ui();
        let mut w = test_window();
        w.source().replace(&"한글 abc 0123456789\r".repeat(300));
        w.source().select(0, 0);
        let rect = w.frame.layout.borrow().editor;
        for mode in [Search::Find, Search::Replace, Search::Closed] {
            w.show_search(mode).unwrap();
            assert_eq!(w.frame.layout.borrow().editor, rect);
        }
        let mut first = None;
        for z in [100, 110, 125, 150, 200, 300, 50, 100] {
            let start = std::time::Instant::now();
            w.quick_zoom(z);
            let dt = start.elapsed();
            let mut rc = RECT::default();
            let mut pos = POINT::default();
            unsafe {
                SendMessageW(w.source().0, EM_GETRECT, 0, (&mut rc as *mut _) as isize);
                SendMessageW(w.source().0, WM_USER + 38, (&mut pos as *mut _) as usize, 0);
                windows_sys::Win32::Graphics::Gdi::MapWindowPoints(
                    w.source().0,
                    w.hwnd(),
                    &mut pos,
                    1,
                );
            }
            eprintln!(
                "zoom {z} {dt:?} rect {} {} pos {} {}",
                rc.left, rc.top, pos.x, pos.y
            );
            let base = first.get_or_insert((rc.left, rc.top, pos.x, pos.y));
            assert_eq!(*base, (rc.left, rc.top, pos.x, pos.y));
        }
    }

    #[test]
    fn wrapping_follows_the_tab_to_a_new_window() {
        use windows_sys::Win32::UI::Controls::EM_GETLINECOUNT;
        let _guard = crate::edit::test_ui();
        let mut w = test_window();
        let cfg = Settings::default();
        w.blank().unwrap();
        let ed = w.source();
        ed.replace(&"긴 줄과 공백이 있는 문서 ".repeat(75));
        ed.select(0, 0);
        w.set_view(View::Split).unwrap();
        let other = w.detach(cfg, 1).unwrap();
        let horizontal = || unsafe { GetWindowLongW(ed.0, GWL_STYLE) as u32 & WS_HSCROLL != 0 };
        let lines = || unsafe { SendMessageW(ed.0, EM_GETLINECOUNT, 0, 0) };
        assert!(lines() > 1);
        assert!(!horizontal());
        other
            .preferences(
                Settings {
                    light: crate::settings::ViewSettings {
                        wrap: false,
                        ..cfg.light
                    },
                    ..cfg
                },
                cfg.light.theme.dark(),
            )
            .unwrap();
        assert_eq!(lines(), 1);
        assert!(horizontal());
        other.preferences(cfg, cfg.light.theme.dark()).unwrap();
        assert!(lines() > 1);
        assert!(!horizontal());
    }

    #[test]
    fn moving_an_inactive_tab_between_light_windows_keeps_file_state_and_native_history() {
        let _guard = crate::edit::test_ui();
        let data = crate::notebook::tests::Scratch::new();
        let path = data.0.join("안건.txt");
        let original = "\u{feff}안건\r\n둘째\n";
        std::fs::write(&path, original).unwrap();
        let mut source = test_window();
        source.open(path.clone()).unwrap();
        let moving = source.source();
        moving.replace("수정 ");
        moving.select(3, 5);
        source.blank().unwrap();
        let current = source.source();
        current.replace("남는 초안");

        let mut dest = test_window();
        dest.source().replace("앞");
        dest.blank().unwrap();
        dest.source().replace("뒤");
        dest.toggle_panel().unwrap();
        assert!(source
            .transfer_tab(0, &mut dest, TabTarget::Insert(1))
            .unwrap());
        assert_eq!(source.count(), 1);
        assert_eq!(source.source().0, current.0);
        assert_eq!(source.current(), 0);
        assert_eq!(current.text().unwrap(), "남는 초안");
        assert_eq!(dest.count(), 3);
        assert_eq!(dest.current(), 1);
        assert!(dest.frame.screen.borrow().settings_open);
        assert!(!dest.panel());
        assert_eq!(dest.tabs[0].edit.text().unwrap(), "앞");
        assert_eq!(dest.tabs[2].edit.text().unwrap(), "뒤");
        assert_eq!(dest.path_index(&path), Some(1));
        assert_eq!(dest.source().0, moving.0);
        assert_eq!(unsafe { GetAncestor(moving.0, GA_ROOT) }, dest.hwnd());
        assert_eq!(moving.selected().unwrap(), "안건");
        assert_eq!(dest.tabs[1].format.eol_name(), "혼합");
        assert_eq!(dest.tabs[1].format.encoding, document::Encoding::Utf8Bom);
        assert!(dest.tabs[1].dirty());
        drop(source);
        dest.edit_command(Cmd::Undo).unwrap();
        assert!(!dest.tabs[1].dirty());
        dest.edit_command(Cmd::Redo).unwrap();
        assert_eq!(moving.text().unwrap(), "수정 안건\r둘째\r");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        assert!(dest.save(false).unwrap());
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            "\u{feff}수정 안건\r\n둘째\n"
        );
    }

    #[test]
    fn moving_the_same_editor_twice_keeps_notifications_after_closing_both_sources() {
        use crate::event::{pop, Event};
        let _guard = crate::edit::test_ui();
        let mut first = test_window();
        let mut second = test_window();
        let mut last = test_window();
        let editor = first.source();
        let parent = unsafe { GetParent(editor.0) };
        assert!(first
            .transfer_tab(0, &mut second, TabTarget::Insert(0))
            .unwrap());
        drop(first);
        assert!(second
            .transfer_tab(0, &mut last, TabTarget::Insert(0))
            .unwrap());
        drop(second);
        assert_eq!(unsafe { GetParent(editor.0) }, parent);
        assert_eq!(unsafe { GetParent(parent) }, last.hwnd());
        while pop().is_some() {}
        editor.replace("마지막 창");
        editor.select(0, 3);
        let mut changed = false;
        let mut selected = false;
        while let Some((owner, event)) = pop() {
            assert_eq!(owner, last.hwnd());
            match event {
                Event::Content(child) => {
                    assert_eq!(child, editor.0);
                    last.content_changed(child);
                    changed = true;
                }
                Event::Cursor => selected = true,
                _ => (),
            }
        }
        assert!(changed && selected);
        assert_eq!(last.frame.screen.borrow().tabs[0].name, "마지막 창");
        assert!(last.frame.screen.borrow().tabs[0].dirty);
        assert_eq!(last.source().selected().unwrap(), "마지막");
    }

    #[test]
    fn last_tab_leaves_a_blank_and_reuses_only_a_pristine_destination() {
        let _guard = crate::edit::test_ui();
        let mut first = test_window();
        let mut second = test_window();
        let ed = first.source();
        ed.replace("첫 글");
        first.toggle_panel().unwrap();
        assert!(!first
            .transfer_tab(1, &mut second, TabTarget::Insert(0))
            .unwrap());
        assert!(first
            .transfer_tab(0, &mut second, TabTarget::Insert(1))
            .unwrap());
        assert!(first.empty_session() && first.panel());
        assert_eq!(first.current(), 1);
        assert_eq!(second.count(), 1);
        assert_eq!(second.source().0, ed.0);
        first.toggle_panel().unwrap();
        first.source().replace("다시 실행");
        first.edit_command(Cmd::Undo).unwrap();
        assert!(first.empty_session());
        assert!(second
            .transfer_tab(0, &mut first, TabTarget::Insert(0))
            .unwrap());
        assert_eq!(first.count(), 2);
        assert_eq!(first.source().0, ed.0);
        first.select(1).unwrap();
        first.edit_command(Cmd::Redo).unwrap();
        assert_eq!(first.source().text().unwrap(), "다시 실행");
        assert!(second.empty_session());
    }

    #[test]
    fn duplicate_file_and_invalid_destinations_do_not_discard_either_buffer() {
        let _guard = crate::edit::test_ui();
        let data = crate::notebook::tests::Scratch::new();
        let path = data.0.join("같은 파일.txt");
        std::fs::write(&path, "원문").unwrap();
        let mut first = test_window();
        let mut second = test_window();
        first.open(path.clone()).unwrap();
        second.open(path).unwrap();
        first.source().replace("첫 ");
        second.source().replace("둘 ");
        assert!(first
            .transfer_tab(0, &mut second, TabTarget::Insert(1))
            .is_err());
        for target in [TabTarget::Insert(2), TabTarget::Book(0), TabTarget::Notes] {
            assert!(!first.transfer_tab(0, &mut second, target).unwrap());
        }
        assert_eq!(first.source().text().unwrap(), "첫 원문");
        assert_eq!(second.source().text().unwrap(), "둘 원문");
        assert!(first.dirty() && second.dirty());
        assert_eq!(
            unsafe { GetAncestor(first.source().0, GA_ROOT) },
            first.hwnd()
        );
    }

    #[test]
    fn moving_a_tab_preserves_unsaved_text_and_native_undo() {
        let _guard = crate::edit::test_ui();
        let mut w = test_window();
        let config = Settings::default();
        assert!(w.detach(config, 1).is_err());
        let original = w.source();
        original.replace("남아 있는 초안");
        w.blank().unwrap();
        let moving = w.source();
        moving.replace("# 한글 문서");
        moving.replace(" 📓");
        moving.select(2, 4);
        w.set_view(View::Split).unwrap();
        let mut second = w.detach(config, 1).unwrap();
        assert_eq!(w.count(), 1);
        assert_eq!(w.source().0, original.0);
        assert_eq!(w.source().text().unwrap(), "남아 있는 초안");
        assert!(w.dirty() && second.dirty());
        assert_eq!(unsafe { GetAncestor(moving.0, GA_ROOT) }, second.hwnd());
        assert_eq!(second.source().0, moving.0);
        assert_eq!(second.source().selected().unwrap(), "한글");
        assert_eq!(second.view(), View::Write);
        assert!(second.frame.preview.get().is_null());
        assert_eq!(second.source().text().unwrap(), "# 한글 문서 📓");
        drop(w);
        second.edit_command(Cmd::Undo).unwrap();
        assert_eq!(second.source().text().unwrap(), "# 한글 문서");
        second.edit_command(Cmd::Redo).unwrap();
        assert_eq!(second.source().text().unwrap(), "# 한글 문서 📓");
    }

    #[test]
    fn reading_positions_survive_pro_settings_theme_and_view_changes() {
        let _guard = crate::edit::test_ui();
        let (_data, mut w) = test_pro();
        let source = w.source();
        let text = (1..=320)
            .map(|n| format!("## 단락 {n}\r\r본문입니다.\r\r"))
            .collect::<String>();
        source.replace(&text);
        source.select(0, 0);
        w.content_changed(source.0);
        let pos = text[..text.find("## 단락 162\r").unwrap()]
            .encode_utf16()
            .count() as i32;
        source.scroll_to(pos);
        assert_eq!(source.top_character(), pos);
        w.set_view(View::Split).unwrap();
        assert_eq!(source.top_character(), pos);
        let preview = Edit(w.frame.preview.get());
        let read = preview.top_character();
        assert!(read > 0);
        w.toggle_panel().unwrap();
        w.preferences(Settings::default(), !Settings::default().light.theme.dark())
            .unwrap();
        w.toggle_panel().unwrap();
        assert_eq!(source.top_character(), pos);
        assert_eq!(preview.top_character(), read);
        w.edit_command(Cmd::Library(crate::command::LibraryCmd::Sidebar))
            .unwrap();
        w.edit_command(Cmd::Library(crate::command::LibraryCmd::Sidebar))
            .unwrap();
        assert_eq!(source.top_character(), pos);
        w.set_view(View::Write).unwrap();
        w.set_view(View::Preview).unwrap();
        assert_eq!(preview.top_character(), read);
        w.set_view(View::Write).unwrap();
        assert_eq!(source.top_character(), pos);
        assert_eq!(source.selection().start, 0);
    }

    #[test]
    fn real_controls_keep_history_and_saved_state() {
        let _guard = crate::edit::test_ui();
        let config = Settings::default();
        let mut w = test_window();
        let first = w.source();
        first.replace("\r");
        w.content_changed(first.0);
        assert!(w.dirty());
        assert_eq!(w.frame.screen.borrow().position, "줄 2, 열 1");
        w.edit_command(Cmd::Undo).unwrap();
        w.content_changed(first.0);
        assert!(!w.dirty());
        w.edit_command(Cmd::Redo).unwrap();
        w.content_changed(first.0);
        assert!(w.dirty());
        first.select(0, -1);
        first.replace("# 첫 메모\r\r둘째 줄");
        first.select(2, 6);
        w.set_view(View::Split).unwrap();
        assert_eq!(w.view(), View::Write);
        assert!(w.frame.preview.get().is_null());
        w.blank().unwrap();
        let second = w.source();
        second.replace("independent");
        w.content_changed(second.0);
        w.preferences(
            Settings {
                light: crate::settings::ViewSettings {
                    zoom: 125,
                    wrap: false,
                    ..config.light
                },
                ..config
            },
            true,
        )
        .unwrap();
        w.select(0).unwrap();
        assert_eq!(w.view(), View::Write);
        assert_eq!(w.source().selected().unwrap(), "첫 메모");
        w.edit_command(Cmd::Mark(markdown::Mark::Bold)).unwrap();
        assert_eq!(w.source().selected().unwrap(), "첫 메모");
        assert_eq!(first.text().unwrap(), "# 첫 메모\r\r둘째 줄");
        w.reorder(1, 0).unwrap();
        assert_eq!(w.current(), 0);
        assert_eq!(w.source().text().unwrap(), "independent");
        assert_eq!(w.view(), View::Write);
        let temp =
            std::env::temp_dir().join(format!("notexx-undo-{}-문서.txt", std::process::id()));
        assert!(!temp.exists());
        w.tabs[0].path = Some(temp.clone());
        assert!(w.save(false).unwrap());
        assert!(!w.tabs[0].dirty());
        assert_eq!(std::fs::read_to_string(&temp).unwrap(), "independent");
        second.replace("!");
        w.content_changed(second.0);
        assert!(w.tabs[0].dirty());
        w.edit_command(Cmd::Undo).unwrap();
        w.content_changed(second.0);
        assert!(!w.tabs[0].dirty());
        w.edit_command(Cmd::Encoding(document::Encoding::Utf8Bom))
            .unwrap();
        assert!(w.tabs[0].dirty());
        w.edit_command(Cmd::Encoding(document::Encoding::Utf8))
            .unwrap();
        assert!(!w.tabs[0].dirty());
        assert!(!w.close_tab(0).unwrap());
        assert_eq!(w.count(), 1);
        assert_eq!(w.source().0, first.0);
        std::fs::remove_file(temp).unwrap();
    }
}
