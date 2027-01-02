//! The Pro window owns one active Markdown buffer. A change of selection is a
//! save boundary: never replace a dirty editor if writing it failed or was cancelled.
use super::*;
use crate::{
    command::{LibraryCmd as Lib, Menu},
    document::wide_os,
    event,
    layout::Row,
    notebook::{temporary_title, BookIcon, Note, Position},
};
use std::ptr::null;
use windows_sys::{core::w, Win32::UI::Shell::ShellExecuteW};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Reload {
    OpenNote,
    Moved,
    Refresh,
    Discard,
}

impl Window {
    pub fn new_pro(settings: Settings, offset: usize, data: &Path) -> io::Result<Self> {
        let (library, view) = Library::open(data)?;
        let mut w = Self::empty(settings, offset, Some(library))?;
        let lib = w.library.as_ref().unwrap();
        w.frame.screen.borrow_mut().pro.as_mut().unwrap().navigation = lib.navigation;
        let mut initial = lib.selected;
        let (tab, warning) = w.read_book(lib, &mut initial)?;
        w.library.as_mut().unwrap().selected = initial;
        w.install_note(tab, view, true, true)?;
        if let Some(error) = warning {
            w.frame
                .notice(format!("이전 노트를 열 수 없습니다. {error}"));
        }
        Ok(w)
    }

    // Selecting a notebook must still expose its list if the most recent file
    // is unreadable. Explicit note selections instead keep the previous editor.
    fn read_book(&self, lib: &Library, pos: &mut Position) -> io::Result<(Tab, Option<io::Error>)> {
        match self.read_note(lib, *pos) {
            Ok(tab) => Ok((tab, None)),
            Err(e) if pos.note.is_some() => {
                pos.note = None;
                Ok((self.read_note(lib, *pos)?, Some(e)))
            }
            Err(e) => Err(e),
        }
    }

    fn read_note(&self, lib: &Library, pos: Position) -> io::Result<Tab> {
        let path = lib.validate(pos)?;
        if pos.note.is_none() {
            return self.make_tab(None, Format::default(), String::new(), None);
        }
        let (format, source, stamp) = document::load(&path)?;
        self.make_tab(Some(path), format, source, Some(stamp))
    }

    fn install_note(
        &mut self,
        mut tab: Tab,
        view: View,
        books: bool,
        notes: bool,
    ) -> io::Result<()> {
        tab.view = view;
        if let Some(old) = self.tabs.pop() {
            self.frame.set_editor(tab.edit, tab.host);
            old.destroy();
        }
        self.tabs.push(tab);
        self.tasks.borrow_mut().clear();
        self.frame.note_save.reset();
        self.frame.note_changed(false);
        self.frame.screen.borrow_mut().search = Search::Closed;
        self.sync_library(books, notes);
        self.reset_title();
        if let Err(e) = self.refresh(true) {
            self.tabs[0].view = View::Write;
            self.refresh(true)?;
            self.frame.notice(format!("편집 보기로 열었습니다. {e}"));
        }
        self.source().select(0, 0);
        self.restore_positions();
        Ok(())
    }

    fn sync_library(&self, books: bool, notes: bool) {
        let lib = self.library.as_ref().unwrap();
        let sidebar = self.frame.sidebar.as_ref().unwrap();
        {
            let mut d = self.frame.screen.borrow_mut();
            let view = d.pro.as_mut().unwrap();
            // Committing an inline title on mouse-down repaints the list but
            // doesn't change which note a row refers to outside search.
            if books
                || (notes
                    && (view.filtering || lib.filtering || view.selected != lib.selected.book))
            {
                view.revision = view.revision.wrapping_add(1);
            }
            if books {
                view.books = Rc::new(
                    lib.books
                        .iter()
                        .enumerate()
                        .map(|(index, book)| Row {
                            style: book.style.clone(),
                            book: index,
                            name: book.name.clone(),
                            detail: book.notes.len().to_string(),
                        })
                        .collect(),
                );
            }
            if notes {
                view.notes = Rc::new(
                    lib.visible
                        .iter()
                        .map(|&pos| {
                            let note = lib.note_at(pos).unwrap();
                            let detail = if lib.filtering {
                                lib.books[pos.book].display_path()
                            } else {
                                note.date()
                            };
                            Row {
                                style: Default::default(),
                                book: pos.book,
                                name: note.title.clone(),
                                detail,
                            }
                        })
                        .collect(),
                );
            }
            view.selected = lib.selected.book;
            view.current = lib.visible.iter().position(|&pos| pos == lib.selected);
            view.note = lib.note_at(lib.selected).map(|n| n.title.clone());
            view.book = lib.book().display_path();
            view.book_empty = lib.book().notes.is_empty();
            view.has_children = lib
                .books
                .get(lib.selected.book + 1)
                .is_some_and(|b| Path::new(&b.name).parent() == Some(Path::new(&lib.book().name)));
            view.filtering = lib.filtering;
            view.dirty = self.dirty();
            if !view.dirty {
                view.failed = false;
            }
        }
        let d = self.frame.screen.borrow();
        sidebar.sync(d.pro.as_ref().unwrap(), books, notes);
    }

    fn remember_note(&self) {
        if let Some(lib) = &self.library {
            let navigation = self.frame.screen.borrow().pro.as_ref().unwrap().navigation;
            if lib.remember(self.view(), navigation).is_err() {
                self.frame
                    .notice("노트북 설정과 마지막 노트 위치를 저장하지 못했습니다.");
            }
        }
    }

    pub fn reset_title(&self) {
        let Some(lib) = &self.library else { return };
        let title = self.frame.sidebar.as_ref().unwrap().title;
        let note = lib.note_at(lib.selected);
        unsafe {
            SetWindowTextW(
                title,
                wide(note.map_or("", |n| n.explicit_title())).as_ptr(),
            );
        }
        self.title_cue(
            note.filter(|n| n.automatic)
                .map_or("제목 없음", |n| &n.title),
        );
    }

    fn title_cue(&self, text: &str) {
        let field = self.frame.sidebar.as_ref().unwrap().title;
        unsafe {
            SendMessageW(
                field,
                windows_sys::Win32::UI::Controls::EM_SETCUEBANNER,
                1,
                wide(text).as_ptr() as isize,
            );
            windows_sys::Win32::Graphics::Gdi::InvalidateRect(field, null(), 0);
        }
    }

    pub(super) fn preview_title(&self) -> bool {
        let lib = self.library.as_ref().unwrap();
        if !lib.note_at(lib.selected).is_some_and(|n| n.automatic) {
            return false;
        }
        let title = temporary_title(&self.source().prefix());
        let mut d = self.frame.screen.borrow_mut();
        let view = d.pro.as_mut().unwrap();
        if view.note.as_ref() == Some(&title) {
            return false;
        }
        view.note = Some(title.clone());
        let row = view.current;
        if let Some(i) = row {
            Rc::make_mut(&mut view.notes)[i].name = title.clone();
        }
        drop(d);
        self.title_cue(&title);
        if let Some(i) = row {
            self.frame.sidebar.as_ref().unwrap().redraw_note(i);
        }
        true
    }

    pub fn commit_title(&mut self) -> io::Result<()> {
        let Some(lib) = &self.library else {
            return Ok(());
        };
        let Some(note) = lib.note_at(lib.selected) else {
            return Ok(());
        };
        let title = self.frame.sidebar.as_ref().unwrap().title;
        let name = field_text(title);
        if note.explicit_title() == name {
            return Ok(());
        }
        let current = lib.current();
        let result = (|| {
            if Stamp::of(&current)? != self.tabs[0].stamp {
                return Err(io::Error::other(
                    "노트가 외부에서 변경되었습니다. Ctrl+R로 새로 고쳐 주세요.",
                ));
            }
            let text = self.source().prefix();
            let lib = self.library.as_mut().unwrap();
            let path = lib.set_title(&name, &text)?;
            self.tabs[0].path = Some(path);
            if lib.filtering {
                self.filter_changed();
            } else {
                self.sync_library(false, true);
            }
            self.title(&self.tabs[0].face());
            self.frame.titlebar();
            self.remember_note();
            Ok(())
        })();
        self.reset_title();
        result
    }

    fn clear_filter(&mut self) {
        let sidebar = self.frame.sidebar.as_ref().unwrap();
        if unsafe { GetWindowTextLengthW(sidebar.filter) } > 0 {
            unsafe {
                SetWindowTextW(sidebar.filter, w!(""));
            }
        }
        self.library.as_mut().unwrap().filter("");
    }

    pub fn filter_changed(&mut self) {
        self.refresh_filter(self.dirty());
    }

    fn refresh_filter(&mut self, use_editor: bool) {
        let Some(sidebar) = &self.frame.sidebar else {
            return;
        };
        let query = field_text(sidebar.filter);
        let draft = if use_editor && !query.is_empty() {
            self.source().text().ok()
        } else {
            None
        };
        self.library
            .as_mut()
            .unwrap()
            .search(&query, draft.as_deref());

        self.sync_library(false, true);
        self.preview_title();
        self.frame.reflow();
    }

    fn focus_filter(&mut self) -> io::Result<()> {
        let sidebar = self.frame.sidebar.as_ref().unwrap();
        self.frame
            .screen
            .borrow_mut()
            .pro
            .as_mut()
            .unwrap()
            .collapsed = false;
        self.frame.reflow();
        if self.frame.layout.borrow().panes.filter.w <= 0 {
            // Snapped windows only have space for notebook and note selectors.
            if let Some(query) = dialog::prompt(
                self.hwnd(),
                "제목 및 본문 검색",
                "검색어",
                &field_text(sidebar.filter),
            )? {
                unsafe {
                    SetWindowTextW(sidebar.filter, wide(&query).as_ptr());
                }
                self.filter_changed();
                event::invoke(self.hwnd(), Cmd::Show(Menu::Notes));
            }
        } else {
            unsafe {
                SetFocus(sidebar.filter);
                SendMessageW(sidebar.filter, EM_SETSEL, 0, -1);
            }
        }
        Ok(())
    }

    fn choose(&mut self, position: Position, clear: bool) -> io::Result<bool> {
        let previous = self.library.as_ref().unwrap().selected;
        if position == previous {
            if clear {
                self.clear_filter();
                self.sync_library(false, true);
                self.frame.reflow();
            }
            return Ok(true);
        }
        let result = self.change_selection(position, clear);
        if !matches!(result, Ok(true)) {
            // LBN_SELCHANGE already changed the native highlight.
            self.sync_library(false, false);
        }
        result
    }

    fn change_selection(&mut self, mut position: Position, book: bool) -> io::Result<bool> {
        if !self.flush_note(true)? {
            return Ok(false);
        }
        let lib = self.library.as_ref().unwrap();
        let (tab, warning) = if book {
            self.read_book(lib, &mut position)?
        } else {
            (self.read_note(lib, position)?, None)
        };
        let view = self.view();
        self.library.as_mut().unwrap().selected = position;
        if book {
            self.clear_filter();
        }
        self.install_note(tab, view, false, book)?;
        self.remember_note();
        if let Some(e) = warning {
            self.frame.notice(format!("노트를 열 수 없습니다. {e}"));
        }
        Ok(true)
    }

    pub fn select_library_item(&mut self, action: Lib) -> io::Result<bool> {
        let lib = self.library.as_ref().unwrap();
        let position = match action {
            Lib::Book(i) if i == lib.selected.book => Some(lib.selected),
            Lib::Book(i) => lib.first_in(i),
            Lib::Note(i) => lib.visible.get(i).copied(),
            _ => None,
        };
        let Some(pos) = position else {
            return Ok(false);
        };
        self.choose(pos, matches!(action, Lib::Book(_)))
    }

    /// Re-enumerate after a filesystem change. Renaming and moving a note can
    /// keep its editor, selection and undo history.
    fn reload_notes(&mut self, target: &Path, why: Reload) -> io::Result<()> {
        let mut library = self.library.as_ref().unwrap().reload(target)?;
        let view = self.view();
        let exact = library.selected.note.is_some() && library.current() == target;
        if !exact && why == Reload::OpenNote {
            return Err(io::Error::other(
                "노트북에서 해당 노트를 찾을 수 없습니다. Ctrl+R로 목록을 새로 고쳐 주세요.",
            ));
        }
        let same = self.tabs[0].path.as_deref() == Some(target);
        let retain = exact
            && (why == Reload::Moved || (same && why != Reload::Discard))
            && self.tabs[0].stamp == Stamp::of(target)?;
        let mut selection = library.selected;
        let (tab, warning) = if retain {
            (None, None)
        } else if !exact {
            let (tab, warning) = self.read_book(&library, &mut selection)?;
            (Some(tab), warning)
        } else {
            (Some(self.read_note(&library, selection)?), None)
        };
        library.selected = selection;
        self.library = Some(library);
        self.clear_filter();
        if let Some(tab) = tab {
            self.install_note(tab, view, true, true)?;
        } else {
            self.tabs[0].path = Some(target.to_owned());
            self.sync_library(true, true);
            self.refresh(false)?;
        }
        self.remember_note();
        if let Some(e) = warning {
            self.frame.notice(format!("노트를 열 수 없습니다. {e}"));
        }
        self.frame.focus_body();
        Ok(())
    }

    pub fn editing_sticky(&self) -> Option<&str> {
        let lib = self.library.as_ref()?;
        if lib.book().name != crate::notebook::stickies::BOOK || !self.editing_note() {
            return None;
        }
        lib.note_at(lib.selected).map(Note::stem)
    }

    fn editing_note(&self) -> bool {
        let sidebar = self.frame.sidebar.as_ref().unwrap();
        let lib = self.library.as_ref().unwrap();
        let title = lib.note_at(lib.selected).map_or("", Note::explicit_title);
        self.dirty()
            || self.frame.composing.get() == self.source().0
            || field_text(sidebar.title) != title
    }

    pub fn refresh_stickies(&mut self, stems: &[String]) -> io::Result<()> {
        let editing = self.editing_note();
        let query = field_text(self.frame.sidebar.as_ref().unwrap().filter);
        let draft = if editing && !query.is_empty() {
            Some(self.source().text()?)
        } else {
            None
        };
        let lib = self.library.as_mut().unwrap();
        let reload = lib.update_stickies(stems, editing)?;
        lib.search(&query, draft.as_deref());
        if reload {
            let lib = self.library.as_ref().unwrap();
            let tab = self.read_note(lib, lib.selected)?;
            self.install_note(tab, self.view(), true, true)?;
        } else {
            self.sync_library(true, true);
            self.preview_title();
            self.frame.reflow();
        }
        Ok(())
    }

    pub fn autosave(&mut self) {
        if self.mode() != Mode::Pro || !self.dirty() {
            return;
        }
        if self.frame.composing.get() == self.source().0 {
            self.frame.note_changed(true);
            return;
        }
        if self.flush_note(false).is_err() {
            self.frame.notice("자동 저장 실패 · Ctrl+S로 확인하세요.");
        } else if self.library.as_ref().unwrap().filtering {
            // The search cache was invalidated. Avoid reopening the file we just wrote.
            self.refresh_filter(true);
        }
    }

    fn flush_note(&mut self, interactive: bool) -> io::Result<bool> {
        if interactive {
            self.commit_title()?;
        }
        if !self.dirty() {
            return Ok(true);
        }
        let outcome = self.write_note(interactive);
        self.frame.note_save.attempted();
        let saved = matches!(outcome, Ok(Some(_)));
        {
            let mut d = self.frame.screen.borrow_mut();
            let view = d.pro.as_mut().unwrap();
            view.failed = !saved;
            view.dirty = !saved;
        }
        self.frame.note_changed(false);
        if let Ok(Some(metadata)) = &outcome {
            self.preview_title();
            self.title(&self.tabs[0].face());
            let lib = self.library.as_mut().unwrap();
            // Do not reset the list or its scroll position on each autosave.
            let title = self
                .frame
                .screen
                .borrow()
                .pro
                .as_ref()
                .unwrap()
                .note
                .clone();
            lib.update_date(title, metadata);
            if !lib.filtering {
                let mut d = self.frame.screen.borrow_mut();
                let view = d.pro.as_mut().unwrap();
                if let (Some(i), Some(note)) = (view.current, lib.note_at(lib.selected)) {
                    let date = note.date();
                    if view.notes[i].detail != date {
                        Rc::make_mut(&mut view.notes)[i].detail = date;
                        self.frame.sidebar.as_ref().unwrap().redraw_note(i);
                    }
                }
            }
        }
        outcome.map(|written| written.is_some())
    }

    fn write_note(&mut self, interactive: bool) -> io::Result<Option<std::fs::Metadata>> {
        let lib = self.library.as_ref().unwrap();
        let path = self.tabs[0]
            .path
            .as_deref()
            .ok_or_else(|| io::Error::other("노트를 선택해 주세요."))?;
        if path != lib.current() {
            return Err(io::Error::other(
                "노트 경로가 변경되었습니다. 사본을 내보낸 뒤 새로 고쳐 주세요.",
            ));
        }
        let stamp = Stamp::of(path)?;
        if stamp != self.tabs[0].stamp {
            if !interactive {
                return Err(io::Error::other("노트가 외부에서 변경되었습니다."));
            }
            let text = format!("다른 곳에서 노트를 변경하거나 삭제했습니다.\n\n{}\n\n현재 내용으로 저장할까요?\n‘취소’를 누르면 편집 내용을 유지합니다. Ctrl+Shift+S로 사본을 내보내거나 Ctrl+R로 다시 읽을 수 있습니다.",path.display());
            if !dialog::confirm(self.hwnd(), "노트 변경 확인", &text, "덮어쓰기") {
                return Ok(None);
            }
        }
        let pos = if stamp.is_some() {
            lib.selected
        } else {
            Position {
                book: lib.selected.book,
                note: None,
            }
        };
        lib.validate(pos)?;
        self.write_document(path.to_owned(), stamp).map(Some)
    }

    pub(super) fn save_pro(&mut self, export: bool) -> io::Result<bool> {
        let Some(path) = self.tabs[0].path.as_deref() else {
            return Ok(false);
        };
        if export {
            let lib = self.library.as_ref().unwrap();
            let note = lib.note_at(lib.selected).unwrap();
            let name = if note.automatic {
                crate::notebook::export_name(&self.source().prefix())
            } else {
                PathBuf::from(path.file_name().unwrap())
            };
            let Some(target) = dialog::save_as(self.hwnd(), &name, Mode::Pro)? else {
                return Ok(false);
            };
            if document::normalized(&target) != document::normalized(path) {
                let stamp = Stamp::of(&target)?;
                let bytes = Format::default().serialize(&self.source().text()?)?;
                document::store(&target, &bytes, stamp)?;
                self.frame.notice("노트 사본을 내보냈습니다.");
                return Ok(true);
            }
        }
        let saved = self.flush_note(true)?;
        if saved {
            self.frame.notice("저장했습니다.");
        }
        Ok(saved)
    }

    pub fn finish_pro(&mut self) -> io::Result<bool> {
        if !self.flush_note(true)? {
            return Ok(false);
        }
        self.remember_note();
        Ok(true)
    }

    pub fn note_copy(&self) -> io::Result<(String, String)> {
        Self::note_from_tab(&self.tabs[self.active])
    }

    fn note_from_tab(tab: &Tab) -> io::Result<(String, String)> {
        let name = tab.suggestion();
        let title = name
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("새 노트");
        // Only interpret a heading when turning an untitled draft into a note.
        // File names and plain Light tab captions keep literal '#' characters.
        let title = if tab.path.is_none() {
            let rest = title.trim_start_matches('#');
            if (1..=6).contains(&(title.len() - rest.len())) && rest.starts_with(' ') {
                rest.trim_start()
            } else {
                title
            }
        } else {
            title
        };
        Ok((title.to_owned(), tab.edit.text()?))
    }

    pub fn copy_into_book(&mut self, name: &str, text: &str) -> io::Result<()> {
        if self.flush_note(true)? {
            self.save_note_copy(None, name, text)?;
            self.frame.notice("현재 노트북에 사본을 저장했습니다.");
        }
        Ok(())
    }

    pub(super) fn receive_tab(&mut self, tab: &Tab, book: Option<usize>) -> io::Result<bool> {
        // Resolve any modal save conflict before reading the Light buffer.
        // Cancellation must never cause the caller to discard the tab.
        if !self.flush_note(true)? {
            return Ok(false);
        }
        let (name, text) = Self::note_from_tab(tab)?;
        self.save_note_copy(book, &name, &text)?;
        let selection = tab.edit.selection();
        self.source().select(selection.start, selection.end);
        self.source().scroll_to(tab.source_position.get());
        self.scroll();
        self.frame.notice("Light 탭을 새 노트로 옮겼습니다.");
        Ok(true)
    }

    fn save_note_copy(&mut self, book: Option<usize>, name: &str, text: &str) -> io::Result<()> {
        let lib = self.library.as_ref().unwrap();
        let book = book.unwrap_or(lib.selected.book);
        let path = lib.create_note_in(book, name, text, true)?;
        self.open_created(book, path, text)
    }

    // New notes and drops can update a single notebook without scanning or
    // reopening unrelated files. Verify the saved text before switching.
    fn open_created(&mut self, book: usize, path: PathBuf, expected: &str) -> io::Result<()> {
        let (format, source, stamp) = document::load(&path)?;
        if source != expected {
            return Err(io::Error::other(
                "저장한 노트 내용이 변경되었습니다. Ctrl+R로 다시 확인해 주세요.",
            ));
        }
        let note = Note::created(&path, &source)?;
        let tab = self.make_tab(Some(path), format, source, Some(stamp))?;
        let view = match self.view() {
            View::Preview => View::Split,
            v => v,
        };
        self.library.as_mut().unwrap().select_created(book, note);
        self.clear_filter();
        self.install_note(tab, view, true, true)?;
        self.remember_note();
        self.frame.focus_body();
        Ok(())
    }

    pub(super) fn import(&mut self, path: PathBuf) -> io::Result<()> {
        let lib = self.library.as_ref().unwrap();
        let absolute = document::normalized(&path);
        let root = document::normalized(&lib.root());
        // Opening a note already in the library selects it without duplicating it.
        if let Ok(relative) = absolute.strip_prefix(root) {
            if relative.components().count() >= 2
                && path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
            {
                let target = lib.root().join(relative);
                if !self.flush_note(true)? {
                    return Ok(());
                }
                return self.reload_notes(&target, Reload::OpenNote);
            }
        }
        let (_, text, _) = document::load(&path)?;
        let title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("새 노트");
        self.copy_into_book(title, &text)
    }

    pub fn drop_note(&mut self, row: usize, book: usize, revision: u64) -> io::Result<()> {
        // A refresh or filter change can give the same row to a different note.
        if self.panel()
            || !self
                .frame
                .screen
                .borrow()
                .pro
                .as_ref()
                .is_some_and(|v| v.can_move(row, book, revision))
        {
            return Ok(());
        }
        if self.select_library_item(Lib::Note(row))? {
            self.change_library(Lib::MoveTo(book))?;
        }
        Ok(())
    }

    pub(super) fn library_command(&mut self, action: Lib) -> io::Result<()> {
        if self.panel() {
            self.toggle_panel()?;
        }
        let owner = self.hwnd();
        let lib = self.library.as_ref().unwrap();
        match action {
            Lib::Book(_) | Lib::Note(_) => {
                let focus = unsafe { GetFocus() };
                if self.select_library_item(action)? {
                    let bar = self.frame.sidebar.as_ref().unwrap();
                    if !bar.is_list(focus) {
                        self.frame.focus_body();
                    }
                }
            }
            Lib::MoveBook { down } => {
                if self.library.as_mut().unwrap().move_book(down) {
                    self.sync_library(true, true);
                    self.frame.invalidate();
                    self.remember_note();
                }
            }
            Lib::ToggleBookDivider | Lib::BookColor(_) | Lib::BookEmoji => {
                let mut style = lib.book().style.clone();
                match action {
                    Lib::ToggleBookDivider => style.divider = !style.divider,
                    Lib::BookColor(color) => {
                        style.icon = color.map_or(BookIcon::Default, BookIcon::Color)
                    }
                    Lib::BookEmoji => {
                        use unicode_segmentation::UnicodeSegmentation;
                        let mut value = match &style.icon {
                            BookIcon::Emoji(s) => s.clone(),
                            _ => "📚".into(),
                        };
                        loop {
                            let Some(input) = dialog::prompt(
                                owner,
                                "노트북 아이콘",
                                "이모지 또는 기호 한 개 입력 (Win + .)",
                                &value,
                            )?
                            else {
                                return Ok(());
                            };
                            let symbol = input.trim();
                            if symbol.graphemes(true).count() == 1
                                && !symbol.chars().any(char::is_control)
                            {
                                style.icon = BookIcon::Emoji(symbol.to_owned());
                                break;
                            }
                            dialog::error(owner, "이모지 또는 기호를 한 개만 입력해 주세요.");
                            value = input;
                        }
                    }
                    _ => unreachable!(),
                }
                let lib = self.library.as_mut().unwrap();
                lib.books[lib.selected.book].style = style;
                self.sync_library(true, false);
                self.frame.invalidate();
                self.remember_note();
            }
            Lib::RenameBook => {
                self.frame.sidebar.as_ref().unwrap().begin_rename(
                    &self.frame,
                    lib.selected.book,
                    lib.book().leaf(),
                );
                self.frame
                    .notice("노트북 이름 변경    Enter로 적용 · Esc로 취소");
            }
            Lib::RenameNote => {
                let field = self.frame.sidebar.as_ref().unwrap().title;
                unsafe {
                    SetFocus(field);
                    SendMessageW(field, EM_SETSEL, 0, -1);
                }
            }
            Lib::Filter => self.focus_filter()?,
            Lib::ClearFilter => {
                self.clear_filter();
                self.sync_library(false, true);
                self.frame.reflow();
                self.frame.focus_body();
            }
            Lib::StackLists => {
                {
                    let mut screen = self.frame.screen.borrow_mut();
                    let view = screen.pro.as_mut().unwrap();
                    view.navigation.stacked = !view.navigation.stacked;
                    view.collapsed = false;
                }
                self.frame.reflow();
                self.frame.preview_later();
                self.remember_note();
            }
            Lib::Sidebar => {
                let layout = self.frame.layout.borrow();
                let compact = !self.frame.screen.borrow().pro.as_ref().unwrap().fits(
                    layout.area.w,
                    layout.status.y - layout.title.bottom(),
                    layout.scale,
                );
                drop(layout);
                if compact {
                    event::invoke(owner, Cmd::Show(Menu::Books));
                } else {
                    let mut d = self.frame.screen.borrow_mut();
                    let view = d.pro.as_mut().unwrap();
                    view.collapsed = !view.collapsed;
                    drop(d);
                    self.frame.reflow();
                    self.frame.focus_body();
                    self.frame.preview_later();
                }
            }
            Lib::OpenFolder | Lib::OpenTrash => {
                let path = if action == Lib::OpenTrash {
                    lib.trash()?
                } else {
                    lib.validate(Position {
                        book: lib.selected.book,
                        note: None,
                    })?
                };
                if unsafe {
                    ShellExecuteW(
                        owner,
                        w!("open"),
                        wide_os(path.as_os_str()).as_ptr(),
                        null(),
                        null(),
                        SW_SHOWNORMAL,
                    )
                } as isize
                    <= 32
                {
                    return Err(io::Error::other("폴더를 열 수 없습니다."));
                }
            }
            Lib::Refresh => {
                self.commit_title()?;
                let target = self.library.as_ref().unwrap().current();
                let why = match self.flush_note(false) {
                    Ok(_) => Reload::Refresh,
                    Err(e) => {
                        if !dialog::confirm(owner, "노트 다시 읽기", &format!("노트를 저장하지 못했습니다.\n{e}\n\n저장하지 않은 변경 내용을 버리고 디스크에서 다시 읽을까요?\n취소한 뒤 Ctrl+Shift+S로 사본을 내보낼 수 있습니다."), "다시 읽기") {
                            return Ok(());
                        }
                        Reload::Discard
                    }
                };
                self.reload_notes(&target, why)?;
            }
            _ => self.change_library(action)?,
        }
        Ok(())
    }

    pub fn commit_book_name(&mut self) -> io::Result<()> {
        let Some(lib) = &self.library else {
            return Ok(());
        };
        let bar = self.frame.sidebar.as_ref().unwrap();
        if !bar.renaming(lib.selected.book) {
            return Ok(());
        }
        let name = field_text(bar.book_name);
        if name.trim() == lib.book().leaf() {
            bar.cancel_rename();
            return Ok(());
        }
        if !self.flush_note(true)? {
            return Ok(());
        }
        self.check_current_note()?;
        let lib = self.library.as_mut().unwrap();
        let bar = self.frame.sidebar.as_ref().unwrap();
        if !bar.renaming(lib.selected.book) {
            return Ok(());
        }
        let target = match lib.rename_book(&name) {
            Ok(path) => path,
            Err(error) => {
                if error.kind() == io::ErrorKind::AlreadyExists {
                    self.frame.notice("같은 이름의 노트북이 있습니다.");
                } else {
                    self.frame.notice(error.to_string());
                }
                unsafe {
                    SendMessageW(bar.book_name, EM_SETSEL, 0, -1);
                }
                return Ok(());
            }
        };
        bar.hide_rename();
        self.reload_notes(&target, Reload::Moved)?;
        let books = self.frame.sidebar.as_ref().unwrap().books;
        unsafe {
            if IsWindowVisible(books) != 0 {
                SetFocus(books);
            }
        }
        self.frame.notice("노트북 이름을 변경했습니다.");
        Ok(())
    }

    fn check_current_note(&self) -> io::Result<()> {
        let lib = self.library.as_ref().unwrap();
        if lib.selected.note.is_some() && Stamp::of(&lib.current())? != self.tabs[0].stamp {
            return Err(io::Error::other(
                "다른 곳에서 노트를 변경하거나 삭제했습니다. Ctrl+R로 새로 고친 뒤 다시 시도해 주세요.",
            ));
        }
        Ok(())
    }

    fn change_library(&mut self, action: Lib) -> io::Result<()> {
        if !self.flush_note(true)? {
            return Ok(());
        }
        if action == Lib::NewNote {
            let lib = self.library.as_ref().unwrap();
            return self.open_created(lib.selected.book, lib.new_draft()?, "");
        }
        let owner = self.hwnd();
        let lib = self.library.as_ref().unwrap();
        let book = lib.book().leaf();
        let note = lib.note_at(lib.selected).map_or("", |n| n.title.as_str());
        let target = match action {
            Lib::NewBook | Lib::NewChild => {
                let (title, mut value) = if action == Lib::NewChild {
                    ("하위 노트북 추가", lib.suggested_child()?)
                } else {
                    ("새 노트북", lib.suggested_book()?)
                };
                loop {
                    let Some(name) = dialog::prompt(owner, title, "노트북 이름", &value)?
                    else {
                        return Ok(());
                    };
                    let result = if action == Lib::NewChild {
                        lib.create_child(&name)
                    } else {
                        lib.create_book(&name)
                    };
                    match result {
                        Ok(path) => break path,
                        Err(error) => {
                            dialog::error(owner, error);
                            value = name;
                        }
                    }
                }
            }
            Lib::RemoveBook => {
                if !dialog::confirm(
                    owner,
                    "노트북 삭제",
                    &format!("빈 노트북 ‘{book}’을 삭제할까요?"),
                    "삭제",
                ) {
                    return Ok(());
                }
                lib.remove_book()?;
                lib.folder().parent().unwrap().to_owned()
            }
            Lib::MoveTo(to) => {
                self.check_current_note()?;
                lib.move_note(to, lib.note_at(lib.selected).unwrap().stem())?
            }
            Lib::TrashNote => {
                if !self.tabs[0].is_blank()
                    && !dialog::confirm(owner, "휴지통으로 이동", &format!("‘{note}’ 노트를 NoteXX 휴지통으로 옮길까요?\n파일 메뉴에서 휴지통 폴더를 열 수 있습니다."), "이동")
                {
                    return Ok(());
                }
                self.check_current_note()?;
                lib.trash_note()?;
                lib.folder()
            }
            _ => return Ok(()),
        };
        let why = match action {
            Lib::MoveTo(_) => Reload::Moved,
            _ => Reload::Refresh,
        };
        self.reload_notes(&target, why)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        edit::test_ui,
        markdown::Mark,
        notebook::tests::Scratch,
        window::tests::{init_ui, test_pro, test_window},
    };
    use std::fs;

    fn editor_path(w: &Window) -> PathBuf {
        w.tabs[0].path.clone().unwrap()
    }

    #[test]
    fn trashing_a_named_note_with_a_blank_body_skips_confirmation() {
        let _guard = test_ui();
        let (data, mut w) = test_pro();
        let path = editor_path(&w);
        let edit = w.source();
        edit.replace(" \t\r\r ");
        w.content_changed(edit.0);
        let trash = data
            .0
            .join("Trash")
            .join(&w.library.as_ref().unwrap().book().name);
        w.library_command(Lib::TrashNote).unwrap();
        assert!(!path.exists());
        assert!(trash.join(path.file_name().unwrap()).is_file());
    }

    #[test]
    fn immediate_drafts_keep_body_and_undo_when_setting_or_clearing_titles() {
        let _guard = test_ui();
        let (data, mut w) = test_pro();
        w.library_command(Lib::NewNote).unwrap();
        let path = editor_path(&w);
        let field = w.frame.sidebar.as_ref().unwrap().title;
        assert!(field_text(field).is_empty());
        let editor = w.source();
        editor.replace("\r## 임시 제목\r본문");
        w.content_changed(editor.0);
        assert_eq!(
            w.frame
                .screen
                .borrow()
                .pro
                .as_ref()
                .unwrap()
                .note
                .as_deref(),
            Some("임시 제목")
        );
        assert_eq!(editor_path(&w), path);
        unsafe {
            SetWindowTextW(field, wide("제목 지정").as_ptr());
        }
        w.commit_title().unwrap();
        assert_eq!(w.source().0, editor.0);
        assert!(editor_path(&w).ends_with("제목 지정.md"));
        assert!(!path.exists());
        unsafe {
            SetWindowTextW(field, wide("첫 노트").as_ptr());
        }
        assert!(w.commit_title().is_err());
        assert!(editor_path(&w).ends_with("제목 지정.md"));
        unsafe {
            SetWindowTextW(field, w!(""));
        }
        w.commit_title().unwrap();
        let cleared = editor_path(&w);
        assert!(w.finish_pro().unwrap());
        drop(w);
        let mut w = Window::new_pro(Settings::default(), 0, &data.0).unwrap();
        assert_eq!(editor_path(&w), cleared);
        assert_eq!(w.source().text().unwrap(), "\r## 임시 제목\r본문");
        assert_eq!(
            w.frame
                .screen
                .borrow()
                .pro
                .as_ref()
                .unwrap()
                .note
                .as_deref(),
            Some("임시 제목")
        );
        w.library_command(Lib::NewNote).unwrap();
        assert_ne!(editor_path(&w), cleared);
        assert_eq!(w.count(), 1);
    }

    #[test]
    fn body_search_uses_unsaved_changes_and_invalidates_cached_text_on_save() {
        let _guard = test_ui();
        let (_data, mut w) = test_pro();
        let filter = w.frame.sidebar.as_ref().unwrap().filter;
        unsafe {
            SetWindowTextW(filter, wide("Needle").as_ptr());
        }
        w.filter_changed();
        assert!(w.library.as_ref().unwrap().visible.is_empty());
        let ed = w.source();
        ed.replace("본문 NEEDLE");
        w.content_changed(ed.0);
        w.filter_changed();
        assert_eq!(w.library.as_ref().unwrap().visible.len(), 1);
        w.autosave();
        w.filter_changed();
        assert_eq!(w.library.as_ref().unwrap().visible.len(), 1);
        ed.select(0, ed.len());
        ed.replace("다른 내용");
        w.content_changed(ed.0);
        w.autosave();
        w.filter_changed();
        assert!(w.library.as_ref().unwrap().visible.is_empty());
    }

    #[test]
    fn toggling_stacked_lists_preserves_the_active_editor_and_remembers_the_choice() {
        let _guard = test_ui();
        let (data, mut w) = test_pro();
        let ed = w.source();
        ed.replace("편집 중");
        w.content_changed(ed.0);
        let command = Cmd::Library(Lib::StackLists);
        w.edit_command(command).unwrap();
        assert_eq!(ed.0, w.source().0);
        assert_eq!(w.source().text().unwrap(), "편집 중");
        assert!(w.dirty());
        assert!(Library::open(&data.0).unwrap().0.navigation.stacked);
        w.edit_command(command).unwrap();
        assert!(!Library::open(&data.0).unwrap().0.navigation.stacked);
        assert!(w.dirty());
    }

    #[test]
    fn pro_has_one_buffer_even_in_settings_and_rejects_all_tab_actions() {
        let _guard = test_ui();
        let (_data, mut w) = test_pro();
        let original = w.source().0;
        assert_eq!(w.mode(), Mode::Pro);
        for cmd in [
            Cmd::New,
            Cmd::Tab(0),
            Cmd::Cycle(false),
            Cmd::MoveTab(0, 1),
            Cmd::CloseTab(0),
            Cmd::Detach,
            Cmd::Show(Menu::Tabs),
        ] {
            assert!(!cmd.allowed(w.mode()));
            w.edit_command(cmd).unwrap();
        }
        w.blank().unwrap();
        assert!(!w.close_tab(0).unwrap());
        assert_eq!(w.count(), 1);
        assert_eq!(w.source().0, original);
        for _ in 0..2 {
            w.toggle_panel().unwrap();
            let d = w.frame.screen.borrow();
            assert!(d.tabs.is_empty());
            assert!(!d.settings_open);
            assert!(w
                .frame
                .layout
                .borrow()
                .buttons
                .iter()
                .all(|&(cmd, _)| cmd.allowed(Mode::Pro)));
        }
        w.source().replace("첫 메모");
        w.source().select(0, 4);
        w.edit_command(Cmd::Mark(Mark::Bold)).unwrap();
        assert_eq!(w.source().text().unwrap(), "**첫 메모**");
        w.edit_command(Cmd::Undo).unwrap();
        assert_eq!(w.source().text().unwrap(), "첫 메모");
    }

    #[test]
    fn heading_characters_are_literal_in_light_and_only_suggest_a_title_on_pro_copy() {
        let _guard = test_ui();
        let mut w = test_window();
        w.source().replace("## 회의록\r본문");
        assert_eq!(w.tabs[0].name(), "## 회의록");
        assert_eq!(w.tabs[0].suggestion(), Path::new("## 회의록.txt"));
        assert_eq!(
            w.note_copy().unwrap(),
            ("회의록".into(), "## 회의록\r본문".into())
        );
        w.blank().unwrap();
        w.source().replace("#메모");
        assert_eq!(w.note_copy().unwrap().0, "#메모");
    }

    #[test]
    fn light_editing_markdown_files_is_plain_and_copy_preserves_the_draft() {
        let _guard = test_ui();
        let mut light = test_window();
        let (data, mut pro) = test_pro();
        let path = data.0.join("원본.md");
        fs::write(&path, "# 제목\n").unwrap();
        light.open(path.clone()).unwrap();
        light.source().replace("수정 ");
        light.source().select(0, 2);
        for cmd in [
            Cmd::View(View::Split),
            Cmd::View(View::Preview),
            Cmd::View(View::Styled),
            Cmd::Mark(Mark::Bold),
            Cmd::Show(Menu::Format),
            Cmd::Library(Lib::NewNote),
        ] {
            assert!(!cmd.allowed(light.mode()));
            light.edit_command(cmd).unwrap();
        }
        assert!(light.frame.preview.get().is_null());
        assert_eq!(light.view(), View::Write);
        assert_eq!(light.source().text().unwrap(), "수정 # 제목\r");
        assert_eq!(light.tabs[0].suggestion(), path);
        let (name, text) = light.note_copy().unwrap();
        pro.copy_into_book(&name, &text).unwrap();
        assert!(light.dirty());
        assert_eq!(light.source().selected().unwrap(), "수정");
        assert_eq!(fs::read_to_string(&path).unwrap(), "# 제목\n");
        assert_eq!(pro.source().text().unwrap(), text);
        assert_eq!(editor_path(&pro).file_name().unwrap(), "원본.md");
        assert_ne!(editor_path(&pro), path);
        assert!(!pro.dirty());
        assert_eq!(pro.count(), 1);
    }

    #[test]
    fn drops_to_a_child_book_and_its_note_list_create_distinct_notes_from_live_text() {
        let _guard = test_ui();
        let (data, mut pro) = test_pro();
        let parent_note = editor_path(&pro);
        let folder = pro.library.as_ref().unwrap().create_child("회의").unwrap();
        pro.library_command(Lib::Refresh).unwrap();
        pro.source().replace("작성 중인 Pro 노트");
        let mut light = test_window();
        let external = data.0.join("안건.txt");
        fs::write(&external, "원문\n").unwrap();
        light.open(external.clone()).unwrap();
        light.source().replace("수정한 ");
        light.source().select(4, 6);
        light.blank().unwrap();
        light.source().replace("## 안건\r두 번째 초안");
        let remaining = light.source().0;
        assert!(light.transfer_tab(0, &mut pro, TabTarget::Book(1)).unwrap());
        assert_eq!(
            fs::read_to_string(&parent_note).unwrap(),
            "작성 중인 Pro 노트"
        );
        assert_eq!(fs::read_to_string(&external).unwrap(), "원문\n");
        assert_eq!(editor_path(&pro), folder.join("안건.md"));
        assert_eq!(pro.source().selected().unwrap(), "원문");
        assert_eq!(light.source().0, remaining);
        assert_eq!(light.count(), 1);
        assert!(light.dirty());

        let filter = pro.frame.sidebar.as_ref().unwrap().filter;
        unsafe {
            SetWindowTextW(filter, wide("없는 검색어").as_ptr());
        }
        pro.filter_changed();
        assert!(pro.library.as_ref().unwrap().visible.is_empty());
        assert!(light.transfer_tab(0, &mut pro, TabTarget::Notes).unwrap());
        assert!(light.empty_session());
        assert_eq!(
            fs::read_to_string(folder.join("안건.md")).unwrap(),
            "수정한 원문\r\n"
        );
        assert_eq!(editor_path(&pro), folder.join("안건 (2).md"));
        assert_eq!(pro.source().text().unwrap(), "## 안건\r두 번째 초안");
        assert_eq!(
            fs::read_to_string(editor_path(&pro)).unwrap(),
            "## 안건\r\n두 번째 초안"
        );
        assert!(!pro.dirty());
        assert_eq!(field_text(filter), "");
        let lib = pro.library.as_ref().unwrap();
        assert_eq!(lib.selected.book, 1);
        assert_eq!(lib.visible.len(), 2);
        assert_eq!(lib.book().notes.len(), 2);
        assert_eq!(pro.count(), 1);
    }

    #[test]
    fn dropping_on_open_pro_exits_settings_and_shows_the_new_note_title() {
        let _guard = test_ui();
        let (_data, mut pro) = test_pro();
        pro.toggle_panel().unwrap();
        let mut light = test_window();
        light.source().replace("# 메모\r작업 내용");
        assert!(light.transfer_tab(0, &mut pro, TabTarget::OpenPro).unwrap());
        assert!(!pro.panel());
        assert_eq!(field_text(pro.hwnd()), "메모 — NoteXX");
        assert_eq!(pro.source().text().unwrap(), "# 메모\r작업 내용");
        assert!(light.empty_session());
    }

    #[test]
    fn failed_pro_drops_preserve_both_editors_and_the_selected_book() {
        let _guard = test_ui();
        let (_data, mut pro) = test_pro();
        let folder = pro.library.as_ref().unwrap().create_child("대상").unwrap();
        pro.library_command(Lib::Refresh).unwrap();
        let old_note = editor_path(&pro);
        let mut light = test_window();
        let source = light.source();
        source.replace("메모");
        source.replace(" ✨");
        source.select(0, 2);
        let previous = pro.source();
        previous.replace("저장할 수 없는 문자 📕");
        pro.edit_command(Cmd::Encoding(document::Encoding::Korean))
            .unwrap();
        assert!(light.transfer_tab(0, &mut pro, TabTarget::Book(1)).is_err());
        assert!(pro.dirty());
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        pro.edit_command(Cmd::Encoding(document::Encoding::Utf8))
            .unwrap();
        fs::remove_dir(&folder).unwrap();
        for index in [1, usize::MAX] {
            assert!(light
                .transfer_tab(0, &mut pro, TabTarget::Book(index))
                .is_err());
        }
        assert_eq!(editor_path(&pro), old_note);
        assert_eq!(pro.source().0, previous.0);
        assert_eq!(previous.text().unwrap(), "저장할 수 없는 문자 📕");
        assert_eq!(light.source().0, source.0);
        assert_eq!(source.text().unwrap(), "메모 ✨");
        assert_eq!(source.selected().unwrap(), "메모");
        assert!(light.dirty());
        light.edit_command(Cmd::Undo).unwrap();
        assert_eq!(source.text().unwrap(), "메모");
    }

    #[test]
    fn autosave_handles_ime_conflicts_and_failed_navigation_without_losing_text() {
        let _guard = test_ui();
        let (_data, mut w) = test_pro();
        let path = editor_path(&w);
        let ed = w.source();
        ed.replace("작성 중");
        w.content_changed(ed.0);
        w.frame.composing.set(ed.0);
        w.autosave();
        assert!(w.dirty());
        assert_eq!(fs::read(&path).unwrap(), b"");
        w.frame.composing.set(std::ptr::null_mut());
        w.autosave();
        assert!(!w.dirty());
        assert_eq!(fs::read_to_string(&path).unwrap(), "작성 중");
        ed.replace(" · 수정");
        w.content_changed(ed.0);
        fs::write(&path, "밖에서 변경한 내용").unwrap();
        w.autosave();
        assert!(w.dirty());
        assert!(w.frame.screen.borrow().pro.as_ref().unwrap().failed);
        assert_eq!(fs::read_to_string(&path).unwrap(), "밖에서 변경한 내용");
        assert_eq!(ed.text().unwrap(), "작성 중 · 수정");
        assert!(w.flush_note(false).is_err());
        fs::remove_file(&path).unwrap();
        w.autosave();
        assert!(!path.exists());
        assert!(w.dirty());
        assert_eq!(ed.text().unwrap(), "작성 중 · 수정");
    }

    #[test]
    fn saves_before_switch_and_restores_the_last_note_and_view() {
        let _guard = test_ui();
        let (data, mut w) = test_pro();
        let first = editor_path(&w);
        let other = w.library.as_ref().unwrap().create_book("개인").unwrap();
        w.library_command(Lib::Refresh).unwrap();
        w.set_view(View::Split).unwrap();
        w.source().replace("# 한글\r- [ ] 저장");
        let book = w
            .library
            .as_ref()
            .unwrap()
            .books
            .iter()
            .position(|b| b.name == "개인")
            .unwrap();
        assert!(w.select_library_item(Lib::Book(book)).unwrap());
        assert!(!w.has_document());
        assert_eq!(w.frame.layout.borrow().editor.w, 0);
        assert_eq!(fs::read_to_string(&first).unwrap(), "# 한글\r\n- [ ] 저장");
        w.copy_into_book("새 글", "둘째").unwrap();
        let second = editor_path(&w);
        assert_eq!(second, other.join("새 글.md"));
        w.source().replace("📒 ");
        w.set_view(View::Styled).unwrap();
        assert!(w.finish_pro().unwrap());
        drop(w);
        let mut w = Window::new_pro(Settings::default(), 0, &data.0).unwrap();
        assert_eq!(w.view(), View::Styled);
        assert_eq!(editor_path(&w), second);
        assert_eq!(w.source().text().unwrap(), "📒 둘째");
        let filter = w.frame.sidebar.as_ref().unwrap().filter;
        unsafe {
            SetWindowTextW(filter, wide("첫 노트").as_ptr());
        }
        w.filter_changed();
        assert!(w.select_library_item(Lib::Note(0)).unwrap());
        assert_eq!(editor_path(&w), first);
        assert_eq!(w.count(), 1);
        assert_eq!(
            w.frame.screen.borrow().pro.as_ref().unwrap().book,
            "기본 노트북"
        );
        w.library_command(Lib::ClearFilter).unwrap();
        assert!(!w.library.as_ref().unwrap().filtering);
    }

    #[test]
    fn external_import_makes_unique_copies_and_existing_library_paths_select_the_note() {
        let _guard = test_ui();
        init_ui();
        let data = Scratch::new();
        let source = data.0.join("참고 자료.txt");
        fs::write(&source, "원문\n둘째 줄").unwrap();
        let mut w = Window::new_pro(Settings::default(), 0, &data.0).unwrap();
        assert!(!w.has_document());
        w.open(source.clone()).unwrap();
        let first = editor_path(&w);
        w.source().replace("복사본 ");
        w.open(source.clone()).unwrap();
        assert_eq!(editor_path(&w).file_name().unwrap(), "참고 자료 (2).md");
        w.open(first.clone()).unwrap();
        assert_eq!(editor_path(&w), first);
        assert_eq!(w.source().text().unwrap(), "복사본 원문\r둘째 줄");
        assert_eq!(w.library.as_ref().unwrap().visible.len(), 2);
        assert_eq!(fs::read_to_string(source).unwrap(), "원문\n둘째 줄");
        assert!(w.frame.screen.borrow().tabs.is_empty());
    }

    #[test]
    fn a_bad_first_note_does_not_lock_the_notebook_or_replace_an_open_note() {
        let _guard = test_ui();
        let (_data, mut w) = test_pro();
        let other = w.library.as_ref().unwrap().create_book("자료").unwrap();
        let broken = other.join("손상.md");
        fs::write(&broken, b"bad\0file\0").unwrap();
        w.library_command(Lib::Refresh).unwrap();
        let index = w
            .library
            .as_ref()
            .unwrap()
            .books
            .iter()
            .position(|b| b.name == "자료")
            .unwrap();
        assert!(w.select_library_item(Lib::Book(index)).unwrap());
        assert!(!w.has_document());
        assert!(!w.frame.screen.borrow().pro.as_ref().unwrap().book_empty);
        assert_eq!(w.library.as_ref().unwrap().visible.len(), 1);
        w.copy_into_book("정상", "정상 내용").unwrap();
        let good = w.source().0;
        let lib = w.library.as_ref().unwrap();
        let bad_index = lib
            .visible
            .iter()
            .position(|p| lib.note_at(*p).unwrap().title == "손상")
            .unwrap();
        assert!(w.select_library_item(Lib::Note(bad_index)).is_err());
        assert_eq!(w.source().0, good);
        assert_eq!(w.source().text().unwrap(), "정상 내용");
        assert_eq!(editor_path(&w), other.join("정상.md"));
        assert_eq!(fs::read(broken).unwrap(), b"bad\0file\0");
    }

    #[test]
    fn arranging_books_preserves_the_live_editor_and_saves_customizations() {
        let _guard = test_ui();
        let (data, mut w) = test_pro();
        let current = editor_path(&w);
        w.library.as_ref().unwrap().create_book("A").unwrap();
        w.reload_notes(&current, Reload::Refresh).unwrap();
        let editor = w.source();
        editor.replace("작성 중");
        w.content_changed(editor.0);
        w.library_command(Lib::MoveBook { down: false }).unwrap();
        assert_eq!(w.library.as_ref().unwrap().selected.book, 0);
        w.library_command(Lib::MoveBook { down: true }).unwrap();
        w.library_command(Lib::ToggleBookDivider).unwrap();
        w.library_command(Lib::BookColor(Some(0x3885ef))).unwrap();
        assert_eq!(w.source().text().unwrap(), "작성 중");
        assert_eq!(editor_path(&w), current);
        let (lib, _) = Library::open(&data.0).unwrap();
        assert_eq!(lib.current(), current);
        assert!(lib.book().style.divider);
        assert_eq!(lib.book().style.icon, BookIcon::Color(0x3885ef));
        w.library_command(Lib::ToggleBookDivider).unwrap();
        w.library_command(Lib::BookColor(None)).unwrap();
        let (lib, _) = Library::open(&data.0).unwrap();
        assert!(!lib.book().style.divider);
        assert_eq!(lib.book().style.icon, BookIcon::Default);
        w.edit_command(Cmd::Undo).unwrap();
        assert_eq!(editor.text().unwrap(), "");
    }

    #[test]
    fn inline_book_rename_retries_invalid_names_and_keeps_the_open_note() {
        let _guard = test_ui();
        let (_data, mut w) = test_pro();
        let original = editor_path(&w);
        let lib = w.library.as_ref().unwrap();
        let folder = lib.folder();
        let sibling = lib.create_book("기존").unwrap();
        lib.create_child("하위").unwrap();
        let selected = lib.selected.book;
        let editor = w.source();
        editor.replace("작성 중");
        let field = w.frame.sidebar.as_ref().unwrap().book_name;
        w.library_command(Lib::RenameBook).unwrap();
        assert_eq!(
            field_text(field),
            folder.file_name().unwrap().to_str().unwrap()
        );
        for name in ["", "A/B", "기존"] {
            unsafe {
                SetWindowTextW(field, wide(name).as_ptr());
            }
            w.commit_book_name().unwrap();
            assert!(w.frame.sidebar.as_ref().unwrap().renaming(selected));
            assert!(sibling.is_dir() && original.exists());
        }
        unsafe {
            SetWindowTextW(field, w!("새 이름"));
        }
        w.commit_book_name().unwrap();
        let renamed = folder.with_file_name("새 이름");
        assert!(!folder.exists());
        assert!(renamed.join("하위").is_dir());
        assert_eq!(editor_path(&w), renamed.join("첫 노트.md"));
        assert_eq!(fs::read_to_string(editor_path(&w)).unwrap(), "작성 중");
        assert_eq!(w.source().0, editor.0);
        w.edit_command(Cmd::Undo).unwrap();
        assert_eq!(w.source().text().unwrap(), "");
    }

    #[test]
    fn compact_book_rename_edits_only_the_leaf_and_ignores_cancelled_commits() {
        let _guard = test_ui();
        let (_data, mut w) = test_pro();
        let child = w.library.as_ref().unwrap().create_child("보관").unwrap();
        w.reload_notes(&child, Reload::Refresh).unwrap();
        w.library_command(Lib::Sidebar).unwrap();
        let field = w.frame.sidebar.as_ref().unwrap().book_name;
        w.library_command(Lib::RenameBook).unwrap();
        assert_eq!(field_text(field), "보관");
        unsafe {
            SetWindowTextW(field, w!("취소"));
        }
        w.frame.sidebar.as_ref().unwrap().cancel_rename();
        w.commit_book_name().unwrap();
        assert!(child.is_dir());
        w.library_command(Lib::RenameBook).unwrap();
        unsafe {
            SetWindowTextW(field, w!("완료"));
        }
        w.commit_book_name().unwrap();
        assert_eq!(
            w.library.as_ref().unwrap().folder(),
            child.with_file_name("완료")
        );
        assert!(!child.exists());
    }

    #[test]
    fn dropping_a_search_result_moves_only_that_note_and_rejects_stale_rows() {
        let _guard = test_ui();
        let (_data, mut w) = test_pro();
        let original = editor_path(&w);
        let child = w.library.as_ref().unwrap().create_child("보관").unwrap();
        let source = child.join("회의.md");
        fs::write(&source, "기록").unwrap();
        w.library_command(Lib::Refresh).unwrap();
        let dest = w.library.as_ref().unwrap().selected.book;
        let revision = |w: &Window| w.frame.screen.borrow().pro.as_ref().unwrap().revision;
        let stale = revision(&w);
        w.source().replace("편집 중");
        unsafe {
            SetWindowTextW(w.frame.sidebar.as_ref().unwrap().filter, w!("회의"));
        }
        w.filter_changed();
        let current = revision(&w);
        assert_eq!(w.library.as_ref().unwrap().visible.len(), 1);
        w.drop_note(0, dest, stale).unwrap();
        w.drop_note(0, dest + 1, current).unwrap();
        assert_eq!(editor_path(&w), original);
        assert!(source.exists());
        w.drop_note(0, dest, current).unwrap();
        assert!(!source.exists());
        assert_eq!(editor_path(&w), original.with_file_name("회의.md"));
        assert_eq!(w.source().text().unwrap(), "기록");
        assert_eq!(fs::read_to_string(original).unwrap(), "편집 중");
    }

    #[test]
    fn note_drop_never_overwrites_an_existing_note() {
        let _guard = test_ui();
        let (_data, mut w) = test_pro();
        let original = editor_path(&w);
        let other = w.library.as_ref().unwrap().create_book("보관함").unwrap();
        let conflict = other.join("첫 노트.md");
        fs::write(&conflict, "기존").unwrap();
        w.library_command(Lib::Refresh).unwrap();
        let view = w.frame.screen.borrow().pro.clone().unwrap();
        w.source().replace("새 내용");
        assert!(w.drop_note(0, 1 - view.selected, view.revision).is_err());
        assert_eq!(editor_path(&w), original);
        assert_eq!(fs::read_to_string(original).unwrap(), "새 내용");
        assert_eq!(fs::read_to_string(conflict).unwrap(), "기존");
    }

    #[test]
    fn moving_keeps_undo_but_refuses_to_move_an_externally_replaced_note() {
        let _guard = test_ui();
        let (_data, mut w) = test_pro();
        let original = editor_path(&w);
        let other = w.library.as_ref().unwrap().create_book("보관함").unwrap();
        w.library_command(Lib::Refresh).unwrap();
        let src = w.library.as_ref().unwrap().selected.book;
        let dest = 1 - src;
        w.source().replace("기록");
        let editor = w.source().0;
        w.library_command(Lib::MoveTo(dest)).unwrap();
        let moved = other.join("첫 노트.md");
        assert_eq!(editor_path(&w), moved);
        assert_eq!(w.source().0, editor);
        assert!(!original.exists());
        assert_eq!(fs::read_to_string(&moved).unwrap(), "기록");
        w.edit_command(Cmd::Undo).unwrap();
        assert_eq!(w.source().text().unwrap(), "");
        w.autosave();
        assert_eq!(fs::read_to_string(&moved).unwrap(), "");
        fs::write(&moved, "외부에서 작성").unwrap();
        assert!(w.library_command(Lib::MoveTo(src)).is_err());
        assert!(!original.exists());
        w.library_command(Lib::Refresh).unwrap();
        assert_eq!(w.source().text().unwrap(), "외부에서 작성");
    }

    #[test]
    fn failed_save_blocks_switch_and_keeps_the_selection_and_undo_history() {
        let _guard = test_ui();
        let (_data, mut w) = test_pro();
        let original = editor_path(&w);
        w.copy_into_book("보관", "이전").unwrap();
        let current = editor_path(&w);
        let target = w
            .library
            .as_ref()
            .unwrap()
            .visible
            .iter()
            .position(|&p| w.library.as_ref().unwrap().validate(p).unwrap() == original)
            .unwrap();
        w.source().replace("📕");
        w.edit_command(Cmd::Encoding(document::Encoding::Korean))
            .unwrap();
        assert!(w.select_library_item(Lib::Note(target)).is_err());
        assert_eq!(editor_path(&w), current);
        assert_eq!(w.source().text().unwrap(), "📕이전");
        assert_eq!(fs::read_to_string(&current).unwrap(), "이전");
        w.edit_command(Cmd::Undo).unwrap();
        assert_eq!(w.source().text().unwrap(), "이전");
        w.edit_command(Cmd::Encoding(document::Encoding::Utf8))
            .unwrap();
        assert!(w.select_library_item(Lib::Note(target)).unwrap());
        assert_eq!(editor_path(&w), original);
    }
}
