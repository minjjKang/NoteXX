use crate::{
    alias,
    command::{Cmd, Search, View},
    dialog,
    document::{self, wide, Format, Stamp},
    edit::{Edit, TextIndex, EM_REDO},
    frame::Frame,
    layout::TabFace,
    markdown,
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
        Controls::{EM_SETSEL, EM_UNDO},
        Input::KeyboardAndMouse::{GetFocus, SetFocus},
        WindowsAndMessaging::*,
    },
};

const PREVIEW_LIMIT: i32 = 2 * 1024 * 1024;

struct Tab {
    edit: Edit,
    path: Option<PathBuf>,
    untitled: String,
    stamp: Option<Stamp>,
    format: Format,
    baseline: Baseline,
    markdown: bool,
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
    fn dirty(&self) -> bool {
        (self.path.is_some() && self.stamp.is_none())
            || self.format.encoding != self.baseline.encoding
            || self.format.eol_name() != self.baseline.eol
            || self.edit.modified()
    }
    fn check_baseline(&self, history: bool) {
        if !self.edit.modified() || self.edit.len() != self.baseline.length {
            return;
        }
        let equal = if let Some(saved) = &self.baseline.text {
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
            name,
            hint,
            dirty: self.dirty(),
            markdown: self.markdown,
        }
    }
    fn suggestion(&self) -> PathBuf {
        let ext = if self.markdown { "md" } else { "txt" };
        if let Some(p) = &self.path {
            let mut name = p.clone();
            if document::is_markdown(p) != self.markdown {
                name.set_extension(ext);
            }
            return name;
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
        PathBuf::from(format!("{stem}.{ext}"))
    }
}

pub struct Window {
    pub frame: Rc<Frame>,
    tabs: Vec<Tab>,
    active: usize,
    next_number: usize,
    index: std::cell::RefCell<TextIndex>,
    scroll_map: std::cell::RefCell<markdown::ScrollMap>,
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
        let frame = Frame::new(settings, offset)?;
        let mut result = Self {
            frame,
            tabs: Vec::new(),
            active: 0,
            next_number: 1,
            index: std::cell::RefCell::default(),
            scroll_map: std::cell::RefCell::default(),
        };
        result.add(None, None, false)?;
        Ok(result)
    }
    pub fn hwnd(&self) -> HWND {
        self.frame.hwnd
    }
    pub fn dirty(&self) -> bool {
        self.tabs.iter().any(Tab::dirty)
    }
    pub fn empty_session(&self) -> bool {
        self.count() == 1
            && self.tabs[0].path.is_none()
            && self.source().len() == 0
            && !self.dirty()
    }
    pub fn count(&self) -> usize {
        self.tabs.len()
    }
    pub fn current(&self) -> usize {
        self.active
    }
    pub fn source(&self) -> Edit {
        self.tabs[self.active].edit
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
        let data = match document::load(&path) {
            Ok(loaded) => Some(loaded),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let text=format!("다음 파일이 없습니다.\n\n{}\n\n새 문서로 열까요? 저장하기 전까지 파일을 만들지 않습니다.",path.display());
                if !dialog::confirm(self.hwnd(), &text) {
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
        self.add(None, None, false)
    }
    fn add(
        &mut self,
        path: Option<PathBuf>,
        data: Option<(Format, String, Stamp)>,
        replace: bool,
    ) -> io::Result<()> {
        let cfg = self.frame.screen.borrow().settings;
        let dark = self.frame.screen.borrow().dark;
        let c = Palette::new(dark);
        let edit = Edit::create(self.hwnd(), false)?;
        edit.palette(dark, c.paper, c.ink, Some(cfg.font));
        edit.wrap(cfg.wrap);
        edit.spacing();
        let (format, source, stamp) = match data {
            Some((format, s, stamp)) => (format, s, Some(stamp)),
            None => (Format::default(), String::new(), None),
        };
        if let Err(e) = edit.set_source(&source) {
            edit.destroy();
            return Err(e);
        }
        edit.zoom(cfg.zoom);
        edit.listen();
        let markdown = path.as_deref().is_some_and(document::is_markdown);
        let untitled = if self.next_number == 1 {
            "제목 없음".into()
        } else {
            format!("제목 없음 {}", self.next_number)
        };
        if path.is_none() {
            self.next_number += 1;
        }
        let baseline = Baseline::new(&format, source, edit.len());
        let tab = Tab {
            edit,
            path,
            untitled,
            stamp,
            format,
            baseline,
            markdown,
            view: View::Write,
            source_position: std::cell::Cell::new(0),
            read_position: std::cell::Cell::new(0),
        };
        self.remember_positions();
        if replace {
            let previous = std::mem::replace(&mut self.tabs[self.active], tab);
            self.frame.set_editor(edit);
            previous.edit.destroy();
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

    fn title(&self, tab: &TabFace) {
        let dirty = if tab.dirty { "• " } else { "" };
        let title = wide(&format!("{dirty}{}", tab.name));
        unsafe {
            SetWindowTextW(self.hwnd(), title.as_ptr());
        }
    }
    fn refresh(&self, reset: bool) -> io::Result<()> {
        self.index.borrow_mut().invalidate();
        let tab = &self.tabs[self.active];
        self.frame.cancel_preview();
        if tab.view != View::Write {
            self.ensure_preview()?;
        }
        self.frame.set_editor(tab.edit);
        let faces: Vec<_> = self.tabs.iter().map(Tab::face).collect();
        self.title(&faces[self.active]);
        {
            let mut screen = self.frame.screen.borrow_mut();
            screen.tabs = faces;
            screen.active = self.active;
            screen.panel = false;
            screen.font_page = false;
            screen.view = tab.view;
            screen.eol = tab.format.eol_name();
            screen.encoding = tab.format.encoding.name();
            screen.notice.clear();
            if tab.view == View::Preview {
                screen.search = Search::Closed;
            }
        }
        self.frame.reflow();
        self.status();
        if tab.view != View::Write {
            self.render(reset)?;
        }
        Ok(())
    }
    pub fn content_changed(&self, child: HWND) {
        let Some(i) = self.tabs.iter().position(|t| t.edit.0 == child) else {
            return;
        };
        self.tabs[i].check_baseline(false);
        let tab = self.tabs[i].face();
        let changed = {
            let d = self.frame.screen.borrow();
            d.tabs.get(i).is_none_or(|old| {
                old.name != tab.name || old.dirty != tab.dirty || old.markdown != tab.markdown
            })
        };
        if changed {
            if i == self.active {
                self.title(&tab);
            }
            self.frame.screen.borrow_mut().tabs[i] = tab;
            self.frame.titlebar();
        }
        if i == self.active {
            self.index.borrow_mut().invalidate();
            self.status();
            if self.view() != View::Write && !self.panel() {
                self.frame.preview_later();
            }
        }
    }
    pub fn status(&self) {
        let ed = self.source();
        let (row, col, selected, count) = self.index.borrow_mut().metrics(ed);
        let mut d = self.frame.screen.borrow_mut();
        d.position = format!("줄 {row}, 열 {col}");
        d.count = if selected > 0 {
            format!("{count}자 중 {selected}자 선택")
        } else {
            format!("{count}자")
        };
        self.frame.status();
    }
    pub fn select(&mut self, i: usize) -> io::Result<()> {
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
        if self.count() < 2 {
            return Err(io::Error::other("탭이 두 개 이상일 때 이동할 수 있습니다."));
        }
        // Both frames live on the same UI thread. Move the native editor so
        // that undo history, composition, selections and unsaved text follow it.
        let mut other = Self::new(cfg, offset)?;
        self.remember_positions();
        if unsafe { SetParent(self.source().0, other.hwnd()) }.is_null() {
            return Err(io::Error::last_os_error());
        }
        // After reparenting, neither window may be dropped on a preview error.
        let moved = self.tabs.remove(self.active);
        let blank = std::mem::replace(&mut other.tabs[0], moved);
        other.next_number = self.next_number;
        self.active = self.active.min(self.count() - 1);
        self.frame.set_editor(self.source());
        other.frame.set_editor(other.source());
        blank.edit.destroy();
        for window in [&mut *self, &mut other] {
            if window.refresh(true).is_err() {
                window.tabs[window.active].view = View::Write;
                let _ = window.refresh(true);
                window
                    .frame
                    .notice("미리보기를 불러오지 못해 편집 보기로 열었습니다.");
            }
            window.restore_positions();
        }
        Ok(other)
    }

    pub fn close_tab(&mut self, i: usize) -> io::Result<bool> {
        if i >= self.count() || !self.confirm_tab(i)? {
            return Ok(false);
        }
        if self.count() == 1 {
            self.next_number = 1;
            self.add(None, None, true)?;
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
        removed.edit.destroy();
        result?;
        Ok(false)
    }
    pub fn confirm_all(&mut self) -> io::Result<bool> {
        for i in 0..self.count() {
            if !self.confirm_tab(i)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
    fn confirm_tab(&mut self, i: usize) -> io::Result<bool> {
        if !self.tabs[i].dirty() {
            return Ok(true);
        }
        self.select(i)?;
        self.frame.show();
        let text=format!("‘{}’의 변경 내용을 저장할까요?\n\n‘아니요’를 선택하면 저장하지 않은 내용이 사라집니다.",self.tabs[i].name());
        match dialog::message(self.hwnd(), &text, MB_ICONQUESTION | MB_YESNOCANCEL) {
            IDYES => self.save(false),
            IDNO => Ok(true),
            _ => Ok(false),
        }
    }

    pub fn save(&mut self, save_as: bool) -> io::Result<bool> {
        let tab = &self.tabs[self.active];
        let path = if let Some(p) = tab.path.as_ref().filter(|_| !save_as) {
            p.clone()
        } else {
            let Some(chosen) = dialog::save_as(self.hwnd(), &tab.suggestion(), tab.markdown)?
            else {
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
            if !dialog::confirm(self.hwnd(), &text) {
                return Ok(false);
            }
        }
        let text = tab.edit.text()?;
        let bytes = tab.format.serialize(&text)?;
        let actual = document::normalized(&path);
        document::store(&actual, &bytes, stamp)?;
        let tab = &mut self.tabs[self.active];
        tab.stamp = Stamp::of(&path)?;
        tab.markdown = document::is_markdown(&path);
        tab.path = Some(path);
        tab.baseline = Baseline::new(&tab.format, text, tab.edit.len());
        tab.edit.saved();
        self.refresh(false)?;
        self.frame.notice("저장했습니다.");
        Ok(true)
    }

    fn ensure_preview(&self) -> io::Result<()> {
        if self.frame.preview.get().is_null() {
            let preview = Edit::create(self.hwnd(), true)?;
            let d = self.frame.screen.borrow();
            let c = Palette::new(d.dark);
            preview.palette(d.dark, c.paper, c.ink, None);
            preview.zoom(d.settings.zoom);
            self.frame.preview.set(preview.0);
        }
        Ok(())
    }
    // Rich Edit may scroll back to the caret when it is hidden or gets a new
    // font. Keep the viewport independent of selection and undo history.
    fn remember_positions(&self) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if self.panel() {
            return;
        }
        if tab.view != View::Preview {
            tab.source_position.set(tab.edit.top_character());
        }
        if tab.view != View::Write && !self.frame.preview.get().is_null() {
            let pos = Edit(self.frame.preview.get()).top_character();
            tab.read_position.set(pos);
            if tab.view == View::Preview && tab.edit.len() <= PREVIEW_LIMIT {
                tab.source_position
                    .set(self.scroll_map.borrow().source_pos(pos));
            }
        }
    }
    fn restore_positions(&self) {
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
    pub fn render(&self, reset: bool) -> io::Result<()> {
        if self.view() == View::Write || self.panel() {
            return Ok(());
        }
        self.ensure_preview()?;
        let width = self.frame.layout.borrow().preview.w;
        let d = self.frame.screen.borrow();
        let dark = d.dark;
        let twips = (self.frame.scale.get().dip(width) - 65).max(100) * 1500 / d.settings.zoom;
        let zoom = d.settings.zoom;
        drop(d);
        let preview = Edit(self.frame.preview.get());
        let rtf = if self.source().len() > PREVIEW_LIMIT {
            markdown::render(
                "큰 문서는 미리보기를 생략합니다. 편집 보기에서 원본을 확인하세요.",
                dark,
                twips,
            )
        } else {
            markdown::render(&self.source().text()?, dark, twips)
        };
        let position = if reset {
            self.tabs[self.active].read_position.get()
        } else {
            preview.top_character()
        };
        preview.set_preview(&rtf.rtf, position)?;
        preview.zoom(zoom);
        self.scroll_map.replace(markdown::ScrollMap::build(
            self.source().len(),
            rtf.starts,
            &preview.units(false)?,
        ));
        self.scroll();
        Ok(())
    }
    pub fn scroll(&self) {
        if self.view() == View::Split && !self.panel() && !self.frame.preview.get().is_null() {
            self.source()
                .sync_scroll(Edit(self.frame.preview.get()), &self.scroll_map.borrow());
        }
    }
    pub fn set_view(&mut self, view: View) -> io::Result<()> {
        self.remember_positions();
        if view != View::Write {
            self.ensure_preview()?;
        }
        let tab = &mut self.tabs[self.active];
        let from_write = tab.view == View::Write;
        tab.view = view;
        if view != View::Write && tab.path.is_none() {
            tab.markdown = true;
        }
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

    pub fn preferences(&self, cfg: Settings, dark: bool) -> io::Result<()> {
        self.remember_positions();
        let mut d = self.frame.screen.borrow_mut();
        let old = d.settings;
        let theme_changed = d.dark != dark;
        d.settings = cfg;
        d.dark = dark;
        drop(d);
        let palette = Palette::new(dark);
        for tab in &self.tabs {
            if theme_changed || old.font != cfg.font {
                tab.edit
                    .palette(dark, palette.paper, palette.ink, Some(cfg.font));
            }
            if cfg.wrap != old.wrap {
                tab.edit.wrap(cfg.wrap);
            }
            if cfg.zoom != old.zoom {
                tab.edit.zoom(cfg.zoom);
            }
        }
        if !self.frame.preview.get().is_null() {
            let preview = Edit(self.frame.preview.get());
            if theme_changed {
                preview.palette(dark, palette.paper, palette.ink, None);
            }
            if cfg.zoom != old.zoom {
                preview.zoom(cfg.zoom);
            }
        }
        if theme_changed {
            self.frame.theme();
        }
        self.frame.reflow();
        if theme_changed || old.zoom != cfg.zoom {
            self.render(false)?;
        }
        if !self.panel() {
            self.restore_positions();
        }
        self.status();
        Ok(())
    }
    fn show_font_page(&self, show: bool) {
        self.frame.screen.borrow_mut().font_page = show;
        self.frame.focus_body();
        self.frame.reflow();
    }
    pub fn toggle_panel(&self) -> io::Result<()> {
        if self.panel() {
            self.refresh(true)?;
            self.focus_and_restore();
        } else {
            self.remember_positions();
            let alias = alias::active().unwrap_or(false);
            let legacy = !alias && alias::legacy_active().unwrap_or(false);
            let mut d = self.frame.screen.borrow_mut();
            d.panel = true;
            d.alias = alias;
            d.legacy_alias = legacy;
            d.search = Search::Closed;
            drop(d);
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
                settings.width = s.dip(bounds.right - bounds.left);
                settings.height = s.dip(bounds.bottom - bounds.top);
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
    fn show_search(&mut self, search: Search) -> io::Result<()> {
        if self.view() == View::Preview {
            self.set_view(View::Split)?;
        }
        let old = self.search();
        let search = if old == Search::Replace && search == Search::Replace {
            Search::Find
        } else {
            search
        };
        self.frame.screen.borrow_mut().search = search;
        self.frame.reflow();
        if search == Search::Closed {
            self.frame.focus_body();
            self.frame.screen.borrow_mut().notice.clear();
            self.frame.status();
        } else {
            let query = self.frame.query;
            if old == Search::Closed {
                let r = self.source().selection();
                if r.end > r.start && r.end - r.start < 8192 {
                    let s = self.source().selected()?;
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
            self.source().0
        } else {
            query
        };
        unsafe {
            SetFocus(next);
            if next != self.source().0 {
                SendMessageW(next, EM_SETSEL, 0, -1);
            }
        }
    }
    fn search_command(&mut self, cmd: Cmd) -> io::Result<()> {
        let query = field_text(self.frame.query);
        if query.is_empty() {
            return self.show_search(Search::Find);
        }
        if self.view() == View::Preview {
            self.set_view(View::Split)?;
        }
        let case = self.frame.screen.borrow().match_case;
        let to = field_text(self.frame.replacement);
        let ed = self.source();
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
        if !found {
            self.frame.notice("일치하는 내용이 없습니다.");
        }
        Ok(())
    }
    pub fn edit_command(&mut self, cmd: Cmd) -> io::Result<()> {
        let (target, read_only) = self.target();
        match cmd {
            Cmd::Save | Cmd::SaveAs => {
                self.save(cmd == Cmd::SaveAs)?;
            }
            Cmd::View(view) => self.set_view(view)?,
            Cmd::FontPage if self.panel() => self.show_font_page(true),
            Cmd::Back if self.frame.screen.borrow().font_page => self.show_font_page(false),
            Cmd::Panel | Cmd::Back => self.toggle_panel()?,
            Cmd::Tab(i) => self.select(i)?,
            Cmd::MoveTab(a, b) => self.reorder(a, b)?,
            Cmd::Cycle(back) => {
                let count = self.count();
                self.select((self.active + if back { count - 1 } else { 1 }) % count)?;
            }
            Cmd::Mark(mark) => {
                if self.view() == View::Preview {
                    self.set_view(View::Split)?;
                }
                if self.tabs[self.active].path.is_none() {
                    self.tabs[self.active].markdown = true;
                }
                self.frame.focus_body();
                self.source().format(mark)?;
                self.content_changed(self.source().0);
            }
            Cmd::Markdown(md) => {
                self.tabs[self.active].markdown = md;
                self.refresh(false)?;
                self.frame.notice(if md {
                    "다른 이름으로 저장할 때 .md를 사용합니다."
                } else {
                    "다른 이름으로 저장할 때 .txt를 사용합니다."
                });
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
            Cmd::Paste | Cmd::Cut | Cmd::Undo | Cmd::Redo | Cmd::Delete if !read_only => {
                target.command(match cmd {
                    Cmd::Paste => WM_PASTE,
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
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_window() -> Window {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| {
            crate::edit::load_library().unwrap();
            crate::frame::register().unwrap();
        });
        Window::new(Settings::default(), 0).unwrap()
    }

    #[test]
    fn changing_editor_font_preserves_content_history_and_preview_in_each_tab() {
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
        w.set_view(View::Split).unwrap();
        let preview = Edit(w.frame.preview.get());
        let before = preview.font_for_test();
        let cfg = Settings {
            font: Font {
                face: family("Segoe UI").unwrap(),
                size: 21,
                style: Style::BoldItalic,
            },
            ..Default::default()
        };
        w.preferences(cfg, cfg.theme.dark()).unwrap();
        for ed in [first, second] {
            assert_eq!(ed.font_for_test(), ("Segoe UI".to_owned(), 420, 3));
        }
        assert_eq!(preview.font_for_test(), before);
        assert_eq!(first.selected().unwrap(), "원본");
        assert!(!first.modified());
        assert_eq!(second.selected().unwrap(), "NoteXX");
        assert!(second.modified());
        w.edit_command(Cmd::Undo).unwrap();
        assert_eq!(second.text().unwrap(), "# NoteXX");
        w.blank().unwrap();
        assert_eq!(w.source().font_for_test(), ("Segoe UI".to_owned(), 420, 3));
        assert!(!w.source().modified());
        w.preferences(Settings::default(), cfg.theme.dark())
            .unwrap();
        for ed in [first, second, w.source()] {
            assert_eq!(ed.font_for_test(), ("Consolas".to_owned(), 260, 0));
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
            .preferences(Settings { wrap: false, ..cfg }, cfg.theme.dark())
            .unwrap();
        assert_eq!(lines(), 1);
        assert!(horizontal());
        other.preferences(cfg, cfg.theme.dark()).unwrap();
        assert!(lines() > 1);
        assert!(!horizontal());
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
        assert_eq!(unsafe { GetParent(moving.0) }, second.hwnd());
        assert_eq!(second.source().0, moving.0);
        assert_eq!(second.source().selected().unwrap(), "한글");
        assert_eq!(second.view(), View::Split);
        assert_eq!(second.source().text().unwrap(), "# 한글 문서 📓");
        drop(w);
        second.edit_command(Cmd::Undo).unwrap();
        assert_eq!(second.source().text().unwrap(), "# 한글 문서");
        second.edit_command(Cmd::Redo).unwrap();
        assert_eq!(second.source().text().unwrap(), "# 한글 문서 📓");
    }

    #[test]
    fn reading_positions_survive_theme_tabs_and_view_changes() {
        let _guard = crate::edit::test_ui();
        let mut w = test_window();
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
        w.preferences(Settings::default(), !Settings::default().theme.dark())
            .unwrap();
        w.toggle_panel().unwrap();
        assert_eq!(source.top_character(), pos);
        assert_eq!(preview.top_character(), read);
        w.blank().unwrap();
        w.select(0).unwrap();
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
        let preview = Edit(w.frame.preview.get());
        assert!(preview.text().unwrap().contains("첫 메모"));
        w.blank().unwrap();
        let second = w.source();
        second.replace("independent");
        w.content_changed(second.0);
        w.preferences(
            Settings {
                zoom: 125,
                wrap: false,
                ..config
            },
            true,
        )
        .unwrap();
        w.select(0).unwrap();
        assert_eq!(w.view(), View::Split);
        assert_eq!(w.source().selected().unwrap(), "첫 메모");
        w.edit_command(Cmd::Mark(markdown::Mark::Bold)).unwrap();
        assert!(w.source().text().unwrap().contains("**첫 메모**"));
        w.edit_command(Cmd::Undo).unwrap();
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
