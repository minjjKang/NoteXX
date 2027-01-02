//! Geometry shared by painting, hit testing, popup placement and accessibility hints.
use crate::{
    accent::Accent,
    command::{Cmd, LibraryCmd as Lib, Menu, Mode, Search, SettingsPage, View},
    markdown::Mark,
    settings::{Settings, Theme},
};
use windows_sys::Win32::Foundation::{HWND, RECT};

// The outermost pixel may be covered by the Windows frame when snapped.
pub const PRO_BORDER: i32 = 2;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
    pub fn right(self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(self) -> i32 {
        self.y + self.h
    }
    pub fn mid_x(self) -> i32 {
        self.x + self.w / 2
    }
    pub fn mid_y(self) -> i32 {
        self.y + self.h / 2
    }
    pub fn hit(self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }
    pub fn inset(self, x: i32, y: i32) -> Self {
        Self::new(self.x + x, self.y + y, self.w - 2 * x, self.h - 2 * y)
    }
    pub fn raw(self) -> RECT {
        RECT {
            left: self.x,
            top: self.y,
            right: self.right(),
            bottom: self.bottom(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Scale(pub i32);
impl Scale {
    pub fn px(self, v: i32) -> i32 {
        (v * self.0 + 48) / 96
    }
    pub fn dip(self, v: i32) -> i32 {
        (v * 96 + self.0 / 2) / self.0
    }
}
impl Default for Scale {
    fn default() -> Self {
        Self(96)
    }
}

#[derive(Default, Debug, Clone)]
pub struct TabFace {
    pub editor: HWND,
    pub name: String,
    pub hint: String,
    pub dirty: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabTarget {
    /// Gap in the destination strip, before removing the dragged tab.
    Insert(usize),
    Book(usize),
    Notes,
    OpenPro,
}

#[derive(Clone)]
pub struct Row {
    pub style: crate::notebook::BookStyle,
    pub book: usize,
    pub name: String,
    pub detail: String,
}

impl Row {
    pub fn book_area(&self, bounds: Rect, scale: Scale) -> Rect {
        let p = |v| scale.px(v);
        let area = bounds.inset(p(7), p(2));
        let depth = self.name.matches('\\').count() as i32;
        let indent = (depth * p(16)).min((area.w - p(107)).max(0));
        Rect::new(area.x + indent, area.y, area.w - indent, area.h)
    }
}

#[derive(Default, Clone)]
pub struct NotebookView {
    pub revision: u64,
    pub navigation: crate::navigation::Navigation,
    pub book: String,
    pub book_empty: bool,
    pub has_children: bool,
    pub note: Option<String>,
    pub books: std::rc::Rc<Vec<Row>>,
    pub notes: std::rc::Rc<Vec<Row>>,
    pub selected: usize,
    pub current: Option<usize>,
    pub filtering: bool,
    pub collapsed: bool,
    pub dirty: bool,
    pub failed: bool,
}

impl NotebookView {
    pub fn fits(&self, width: i32, height: i32, scale: Scale) -> bool {
        if self.navigation.stacked {
            width >= scale.px(620) && height >= scale.px(crate::navigation::MIN_STACK_HEIGHT)
        } else {
            width >= scale.px(860)
        }
    }

    pub fn can_move(&self, row: usize, book: usize, revision: u64) -> bool {
        self.revision == revision
            && book < self.books.len()
            && self.notes.get(row).is_some_and(|n| n.book != book)
    }
}

#[derive(Clone, Copy)]
pub struct SwitchMotion {
    pub cmd: Cmd,
    pub start: std::time::Instant,
    pub from: f32,
}
impl SwitchMotion {
    pub fn progress(self) -> f32 {
        (self.start.elapsed().as_secs_f32() / 0.17).min(1.0)
    }
    pub fn position(self, on: bool) -> f32 {
        let t = self.progress();
        self.from + (u8::from(on) as f32 - self.from) * t * (2.0 - t)
    }
}
impl SettingsPage {
    pub fn rows(self) -> &'static [Cmd] {
        match self {
            Self::General => &[
                Cmd::DateFormat,
                Cmd::Background,
                Cmd::NoteXXAlias,
                Cmd::Alias,
            ],
            Self::View => &[
                Cmd::ViewTarget(Some(Mode::Light)),
                Cmd::Theme(Theme::System),
                Cmd::Accent(Accent::System),
                Cmd::Settings(Self::Fonts),
                Cmd::Wrap,
            ],
            Self::Info => &[Cmd::CheckUpdate, Cmd::Automatic],
            Self::Fonts | Self::Associations => &[],
        }
    }
}
#[derive(Default, Clone)]
pub struct Display {
    pub pro: Option<NotebookView>,
    pub tabs: Vec<TabFace>,
    pub tab_start: Option<usize>,
    pub active: usize,
    pub view: View,
    pub search: Search,
    pub search_bottom: bool,
    pub match_case: bool,
    pub panel: bool,
    pub settings_open: bool,
    pub page: SettingsPage,
    pub motion: Option<SwitchMotion>,
    pub dark: bool,
    pub applied_accent: Option<crate::accent::Colors>,
    pub settings: Settings,
    pub view_target: Option<Mode>,
    pub alias: bool,
    pub notexx_alias: bool,
    pub extensions: crate::associations::Selection,
    pub legacy_alias: bool,
    pub checking: bool,
    pub position: String,
    pub count: String,
    pub encoding: &'static str,
    pub eol: &'static str,
    pub notice: String,
    pub split: i32,
}

impl Display {
    pub fn current_view(&self) -> crate::settings::ViewSettings {
        self.settings.view(self.mode())
    }

    pub fn target_view(&self) -> crate::settings::ViewSettings {
        self.settings.view(self.view_target.unwrap_or(self.mode()))
    }
    pub fn switch(&self, cmd: Cmd) -> Option<bool> {
        Some(match cmd {
            Cmd::Wrap => self.target_view().wrap,
            Cmd::Background => self.settings.background,
            Cmd::NoteXXAlias => self.notexx_alias,
            Cmd::Alias => self.alias,
            Cmd::Automatic => self.settings.automatic,
            _ => return None,
        })
    }
    pub fn mode(&self) -> Mode {
        if self.pro.is_some() {
            Mode::Pro
        } else {
            Mode::Light
        }
    }
    pub fn has_document(&self) -> bool {
        self.pro.as_ref().is_none_or(|p| p.note.is_some())
    }
}

#[derive(Default)]
pub struct Panes {
    pub books: Rect,
    pub notes: Rect,
    pub book_list: Rect,
    pub note_list: Rect,
    pub filter: Rect,
    pub heading: Rect,
    pub title_field: Rect,
}

#[derive(Default)]
pub struct Layout {
    pub panes: Panes,
    pub body: Rect,
    pub area: Rect,
    pub title: Rect,
    pub toolbar: Rect,
    pub status: Rect,
    pub save_status: Rect,
    pub editor: Rect,
    pub preview: Rect,
    pub modes: Rect,
    pub overlay: Rect,
    pub find_box: Rect,
    pub replace_box: Rect,
    pub separators: Vec<Rect>,
    pub buttons: Vec<(Cmd, Rect)>,
    pub cards: Vec<Rect>,
    pub scale: Scale,
}

impl Layout {
    pub fn button(&self, cmd: Cmd) -> Option<Rect> {
        self.buttons
            .iter()
            .find_map(|(c, r)| (*c == cmd).then_some(*r))
    }
    pub fn hit(&self, x: i32, y: i32) -> Option<Cmd> {
        self.buttons
            .iter()
            .rev()
            .find_map(|(c, r)| r.hit(x, y).then_some(*c))
    }
    pub fn toolbar_at(&self, x: i32, y: i32) -> Option<Cmd> {
        let cmd = self.hit(x, y)?;
        // The Pro menus share popup navigation with the editor toolbar.
        ((!cmd.divider() && self.toolbar.hit(x, y))
            || matches!(cmd, Cmd::Show(Menu::File | Menu::Edit | Menu::View)))
        .then_some(cmd)
    }
    pub fn visible_tabs(&self) -> impl DoubleEndedIterator<Item = (usize, Rect)> + '_ {
        self.buttons.iter().filter_map(|&(cmd, rect)| match cmd {
            Cmd::Tab(index) => Some((index, rect)),
            _ => None,
        })
    }

    pub fn light_target(
        &self,
        x: i32,
        y: i32,
        from: Option<usize>,
        documents: usize,
    ) -> Option<TabTarget> {
        if self.hit(x, y) == Some(Cmd::OpenPro) {
            return Some(TabTarget::OpenPro);
        }
        if from.is_none() && self.editor.hit(x, y) && !self.overlay.hit(x, y) {
            return Some(TabTarget::Insert(documents));
        }
        if !self.title.hit(x, y) || x >= self.button(Cmd::Minimize)?.x {
            return None;
        }
        // Within one strip, dropping on a tab still moves to that tab's
        // position. Incoming tabs can be inserted on either side of a title.
        let mut slot = 0;
        for (index, rect) in self.visible_tabs() {
            if index >= documents {
                return Some(TabTarget::Insert(documents));
            }
            if x < rect.x {
                return Some(TabTarget::Insert(index));
            }
            if x < rect.right() {
                let after = from.map_or(x >= rect.mid_x(), |start| start < index);
                return Some(TabTarget::Insert(index + usize::from(after)));
            }
            slot = index + 1;
        }
        Some(TabTarget::Insert(slot))
    }

    pub fn tab_marker(&self, slot: usize) -> Option<Rect> {
        let (_, last) = self.visible_tabs().next_back()?;
        let x = self.button(Cmd::Tab(slot)).map_or(last.right(), |r| r.x);
        let w = self.scale.px(3);
        Some(Rect::new(x - w / 2, last.y, w, last.h - self.scale.px(2)))
    }
    fn add(&mut self, cmd: Cmd, rect: Rect) {
        self.buttons.push((cmd, rect));
    }

    fn menus(&mut self, mut x: i32, bar: Rect) -> i32 {
        let w = self.scale.px(48);
        let h = self.scale.px(32);
        for menu in [Menu::File, Menu::Edit, Menu::View] {
            self.add(Cmd::Show(menu), Rect::new(x, bar.mid_y() - h / 2, w, h));
            x += w;
        }
        x
    }

    pub fn build(width: i32, height: i32, scale: Scale, d: &Display) -> Self {
        let p = |n| scale.px(n);
        let mut l = Self {
            area: Rect::new(0, 0, width, height),
            title: Rect::new(0, 0, width, p(46)),
            toolbar: Rect::new(0, p(46), width, p(48)),
            status: Rect::new(0, height - p(31), width, p(31)),
            scale,
            ..Default::default()
        };
        if d.pro.is_some() {
            if !d.panel {
                l.add(
                    Cmd::Library(Lib::Sidebar),
                    Rect::new(p(11), p(8), p(34), p(30)),
                );
                // Leave a draggable gap even at the minimum window width.
                l.menus(p(if width < p(540) { 120 } else { 138 }), l.title);
                let light = p(if width < p(680) { 34 } else { 134 });
                l.add(
                    Cmd::NewWindow,
                    Rect::new(width - p(159) - light, p(8), light, p(30)),
                );
            }
        } else {
            // A short leading inset and a permanent drag target before the caption buttons.
            let mut x = p(10);
            let end = width - p(184);
            let count = d.tabs.len();
            let usable = (end - x - p(42)).max(p(90));
            let overflow = usable < count as i32 * p(126);
            let available = usable - if overflow { p(34) } else { 0 };
            let fit = (available / p(126)).max(1) as usize;
            let shown = count.min(fit);
            let start = d
                .tab_start
                .unwrap_or_else(|| (d.active + 1).saturating_sub(shown))
                .min(count - shown);
            let tab_width = (available / shown.max(1) as i32).min(p(222));
            for i in start..start + shown {
                let r = Rect::new(x, p(7), tab_width - p(2), l.title.h - p(7));
                l.add(Cmd::Tab(i), r);
                l.add(
                    Cmd::CloseTab(i),
                    Rect::new(r.right() - p(32), r.mid_y() - p(12), p(24), p(24)),
                );
                x += tab_width;
            }
            l.add(Cmd::New, Rect::new(x + p(4), p(10), p(32), p(32)));
            if overflow {
                l.add(
                    Cmd::Show(Menu::Tabs),
                    Rect::new(x + p(38), p(10), p(30), p(32)),
                );
            }
        }
        for (i, c) in [Cmd::Minimize, Cmd::Maximize, Cmd::CloseWindow]
            .into_iter()
            .enumerate()
        {
            l.add(
                c,
                Rect::new(width - p(46) * (3 - i as i32), 0, p(46), p(40)),
            );
        }
        if d.panel {
            l.settings_layout(d.page);
            return l;
        }
        let mut x = if let Some(pro) = &d.pro {
            let top = l.title.bottom();
            let full = Rect::new(0, top, width, l.status.y - top);
            l.body = l.library_layout(full, pro);
            l.body.x + p(9)
        } else {
            let top = l.toolbar.bottom() + 1;
            l.body = Rect::new(0, top, width, (l.status.y - top).max(1));
            let x = l.menus(p(9), l.toolbar);
            let y = l.toolbar.mid_y() - p(16);
            l.separators.push(Rect::new(x + p(9), y + p(7), 1, p(18)));
            x + p(20)
        };
        let y = if d.has_document() {
            l.toolbar.mid_y()
        } else {
            l.panes.heading.mid_y()
        } - p(32) / 2;
        let mut right = width - p(10);
        let search = if d.has_document() {
            Cmd::Search(Search::Find)
        } else {
            Cmd::Library(Lib::Filter)
        };
        for c in [Cmd::Panel, search] {
            right -= p(36);
            l.add(c, Rect::new(right, y, p(34), p(32)));
        }
        right -= p(if d.pro.is_some() { 8 } else { 12 });
        if d.pro.is_none() {
            for cmd in [Cmd::Open, Cmd::Save, Cmd::NewWindow] {
                l.add(cmd, Rect::new(x, y, p(36), p(32)));
                x += p(36);
            }
            l.add(Cmd::OpenPro, Rect::new(right - p(106), y, p(106), p(32)));
        } else if d.has_document() {
            let controls = [
                (Cmd::Show(Menu::Heading), 42),
                (Cmd::Mark(Mark::Bold), 32),
                (Cmd::Mark(Mark::Italic), 32),
                (Cmd::Mark(Mark::Strike), 32),
                (Cmd::Show(Menu::List), 42),
                (Cmd::Mark(Mark::Task), 32),
                (Cmd::Mark(Mark::Quote), 32),
                (Cmd::Mark(Mark::Code), 32),
                (Cmd::Mark(Mark::Link), 32),
            ];
            let gap = p(8);
            let all = controls.iter().map(|(_, size)| p(*size)).sum::<i32>() + 2 * gap;
            let width = p(35);
            let modes_width = width * 4 + 2 * p(3);
            right -= modes_width;
            l.modes = Rect::new(right, l.toolbar.mid_y() - p(34) / 2, modes_width, p(34));
            let mut mx = right + p(3);
            for mode in [View::Write, View::Styled, View::Split, View::Preview] {
                l.add(
                    Cmd::View(mode),
                    Rect::new(mx, l.modes.mid_y() - p(28) / 2, width, p(28)),
                );
                mx += width;
            }

            let room = right - x - p(10);
            let limit = if room >= all {
                right - p(10)
            } else {
                right - p(50)
            };
            for (i, (cmd, size)) in controls.into_iter().enumerate() {
                let pad = if i == 4 || i == 6 { gap } else { 0 };
                if x + p(size) + pad > limit {
                    l.add(Cmd::Show(Menu::Format), Rect::new(x, y, p(35), p(32)));
                    break;
                }
                if pad > 0 {
                    l.separators
                        .push(Rect::new(x + pad / 2, y + p(7), 1, p(18)));
                }
                x += pad;
                l.add(cmd, Rect::new(x, y, p(size), p(32)));
                x += p(size);
            }
        }

        let body = l.body;
        if d.search != Search::Closed {
            let ow = (body.w - p(24)).min(p(474));
            let oh = p(if d.search == Search::Replace { 96 } else { 54 });
            let oy = if d.search_bottom {
                l.status.y - oh - p(12)
            } else {
                body.y + p(12)
            };
            l.overlay = Rect::new(width - ow - p(12), oy, ow, oh);
            let start = l.overlay.x + p(10);
            let bw = ow - p(214);
            l.find_box = Rect::new(start, oy + p(10), bw, p(34));
            let sy = l.find_box.y;
            let sx = l.find_box.right() + p(6);
            for (i, c) in [
                Cmd::MatchCase,
                Cmd::Find(true),
                Cmd::Find(false),
                Cmd::Search(Search::Replace),
            ]
            .into_iter()
            .enumerate()
            {
                l.add(c, Rect::new(sx + p(38) * i as i32, sy, p(36), p(34)));
            }
            l.add(
                Cmd::Search(Search::Closed),
                Rect::new(l.overlay.right() - p(44), sy, p(35), p(34)),
            );
            let top = sy + p(42);
            if d.search == Search::Replace {
                l.replace_box = Rect::new(start, top, bw, p(34));
                l.add(Cmd::ReplaceOne, Rect::new(sx, top, p(72), p(34)));
                l.add(Cmd::ReplaceAll, Rect::new(sx + p(78), top, p(100), p(34)));
            }
        }
        if !d.has_document() {
            l.add(
                Cmd::Library(Lib::NewNote),
                Rect::new(body.mid_x() - p(87), body.mid_y() + p(14), p(174), p(36)),
            );
            return l;
        }
        match d.view {
            View::Write | View::Styled => l.editor = body,
            View::Preview => l.preview = body,
            View::Split => {
                let split = body.x
                    + body.w
                        * if d.split == 0 {
                            500
                        } else {
                            d.split.clamp(250, 750)
                        }
                        / 1000;
                let div = Rect::new(split - p(3), body.y, 2 * p(3) + 1, body.h);
                l.editor = Rect::new(body.x, body.y, div.x - body.x, body.h);
                l.preview = Rect::new(div.right(), body.y, width - div.right(), body.h);
                l.add(Cmd::Divider, div);
            }
        }
        if l.overlay.w > 0 {
            l.buttons.sort_by_key(|(cmd, _)| *cmd != Cmd::Divider);
        }
        right = width - p(7);
        if d.pro.is_some() {
            right -= p(104);
            l.save_status = Rect::new(right, l.status.y, p(104), l.status.h);
        }
        let narrow = width < p(630);
        for (menu, w) in [
            (Menu::Encoding, if d.encoding.len() > 7 { 104 } else { 69 }),
            (Menu::Eol, if narrow { 53 } else { 62 }),
            (Menu::Zoom, if narrow { 55 } else { 64 }),
        ] {
            right -= p(w);
            l.add(
                Cmd::Show(menu),
                Rect::new(right, l.status.y + p(2), p(w), l.status.h - p(4)),
            );
        }
        l
    }

    fn library_layout(&mut self, full: Rect, view: &NotebookView) -> Rect {
        let scale = self.scale;
        let p = |n| scale.px(n);
        let height = p(56);
        let wide = !view.collapsed && view.fits(full.w, full.h, scale);
        let mut header = Rect::new(0, full.y, full.w, height);
        if wide {
            let size = view.navigation.sizes(scale.dip(full.w), scale.dip(full.h));
            let bw = p(size.books);
            let nw = p(size.notes);
            let grip = p(4);
            let books = Rect::new(
                0,
                full.y,
                bw,
                if size.stacked { p(size.height) } else { full.h },
            );
            let notes = if size.stacked {
                self.add(
                    Cmd::BooksDivider,
                    Rect::new(0, books.bottom() - grip, bw - grip, 2 * grip),
                );
                Rect::new(0, books.bottom(), nw, full.h - books.h)
            } else {
                self.add(
                    Cmd::BooksDivider,
                    Rect::new(bw - grip, full.y, 2 * grip, full.h),
                );
                Rect::new(bw, full.y, nw, full.h)
            };
            self.add(
                Cmd::NotesDivider,
                Rect::new(notes.right() - grip, full.y, 2 * grip, full.h),
            );
            self.panes.books = books;
            self.panes.notes = notes;
            let y = full.y + p(12);
            self.add(
                Cmd::Library(Lib::NewBook),
                Rect::new(bw - p(73), y, p(32), p(32)),
            );
            self.add(
                Cmd::Show(Menu::Book),
                Rect::new(bw - p(40), y, p(32), p(32)),
            );
            // WS_CLIPCHILDREN excludes the list box from the frame's paint region.
            self.panes.book_list = Rect::new(
                PRO_BORDER,
                full.y + height,
                bw - grip - PRO_BORDER,
                books.h - height - if size.stacked { grip } else { 0 },
            );
            if view.note.is_some() {
                self.add(
                    Cmd::Library(Lib::NewNote),
                    Rect::new(notes.right() - p(111), notes.y + p(12), p(98), p(32)),
                );
            }
            self.panes.filter = Rect::new(notes.x + p(12), notes.y + height, nw - p(24), p(32));
            let field = self.panes.filter;
            if view.filtering {
                self.add(
                    Cmd::Library(Lib::ClearFilter),
                    Rect::new(field.right() - p(28), field.y + p(2), p(26), field.h - p(4)),
                );
            }
            let start = field.bottom() + p(10);
            self.panes.note_list =
                Rect::new(notes.x + grip, start, nw - 2 * grip, full.bottom() - start);
            header.x = notes.right();
            header.w = full.w - header.x;
            if view.note.is_some() {
                self.panes.title_field = Rect::new(
                    header.x + p(19),
                    header.mid_y() - p(11),
                    header.w - p(38),
                    p(24),
                );
            }
        } else {
            if view.note.is_some() {
                self.panes.title_field =
                    Rect::new(p(19), header.bottom() + p(6), full.w - p(38), p(24));
                header.h += p(38);
            }
            // Keep both selectors reachable in snapped windows.
            let first = p(12);
            let gap = p(6);
            let limit = full.w - if view.note.is_some() { p(116) } else { p(90) };
            let bw = ((limit - first) / 2).min(p(230));
            self.add(
                Cmd::Show(Menu::Books),
                Rect::new(first, full.y + p(10), bw, p(36)),
            );
            self.add(
                Cmd::Show(Menu::Notes),
                Rect::new(
                    first + bw + gap,
                    full.y + p(10),
                    limit - first - bw - gap,
                    p(36),
                ),
            );
            if view.note.is_some() {
                self.add(
                    Cmd::Library(Lib::NewNote),
                    Rect::new(limit + gap, full.y + p(12), p(98), p(32)),
                );
            }
        }
        self.panes.heading = header;
        let tools_height = if view.note.is_some() { p(48) } else { 0 };
        self.toolbar = Rect::new(header.x, header.bottom(), header.w, tools_height);
        let top = self.toolbar.bottom() + 1;
        Rect::new(header.x, top, header.w, (full.bottom() - top).max(1))
    }

    fn settings_layout(&mut self, page: SettingsPage) {
        let scale = self.scale;
        let p = |n| scale.px(n);
        let width = self.area.w;
        let compact = width < p(690);
        let nav = if compact { p(40) } else { p(205) };
        let margin = p(6);
        let gap = if compact { p(10) } else { p(20) };
        let content_left = margin + nav;
        let available = width - content_left;
        let w = (available - 2 * gap).min(p(730));
        let x = content_left + (available - w) / 2;
        let y = self.title.bottom() + p(6);
        self.add(Cmd::Back, Rect::new(margin, y, p(40), p(36)));
        let first = y + p(46);
        for (i, item) in SettingsPage::NAV.into_iter().enumerate() {
            let top = if item == SettingsPage::Info {
                self.area.bottom() - margin - p(38)
            } else {
                first + i as i32 * p(42)
            };
            self.add(Cmd::Settings(item), Rect::new(margin, top, nav, p(38)));
        }
        if page == SettingsPage::Associations {
            let count = crate::associations::EXTENSIONS.len();
            let rows = (count + 1).div_ceil(2) as i32;
            let pitch = ((self.area.h - first - p(38)) / rows).min(p(62));
            self.cards.push(Rect::new(x, first, w, rows * pitch));
            let cell = w / 2;
            for i in 0..=count {
                let left = x + (i % 2) as i32 * cell;
                let top = first + (i / 2) as i32 * pitch;
                self.add(
                    Cmd::ToggleExtension(i.checked_sub(1)),
                    Rect::new(left + p(4), top + p(3), cell - p(8), pitch - p(6)),
                );
            }
            self.add(
                Cmd::FileAssociations,
                Rect::new(x + w - p(112), y + p(2), p(112), p(32)),
            );
            return;
        }
        if page == SettingsPage::Fonts {
            self.add(
                Cmd::FontReset,
                Rect::new(x + w - p(112), y + p(2), p(112), p(32)),
            );
            let controls = Rect::new(x, first, w, p(85));
            self.cards.push(controls);
            let left = x + p(15);
            let row = first + p(35);
            let size = p(135);
            let style = if w < p(540) { p(117) } else { p(145) };
            let family = w - p(54) - style - size;
            self.add(Cmd::FontFamily, Rect::new(left, row, family, p(34)));
            self.add(
                Cmd::FontStyle,
                Rect::new(left + family + p(12), row, style, p(34)),
            );
            let start = x + w - p(15) - size;
            self.add(Cmd::FontStep(-1), Rect::new(start, row, p(32), p(34)));
            self.add(
                Cmd::FontSize,
                Rect::new(start + p(32), row, size - 2 * p(32), p(34)),
            );
            self.add(
                Cmd::FontStep(1),
                Rect::new(start + size - p(32), row, p(32), p(34)),
            );
            let top = controls.bottom() + p(8);
            self.cards.push(Rect::new(
                x,
                top,
                w,
                (self.area.h - top - p(16)).min(p(206)),
            ));
            return;
        }
        let rows = page.rows();
        let pitch = ((self.area.h - first - p(10)) / rows.len() as i32).min(p(76));
        for (i, &cmd) in rows.iter().enumerate() {
            let card = Rect::new(x, first + i as i32 * pitch, w, pitch - p(4));
            self.cards.push(card);
            match cmd {
                Cmd::ViewTarget(_) | Cmd::Theme(_) | Cmd::Accent(_) => {
                    let tw = p(76);
                    let choices = if matches!(cmd, Cmd::ViewTarget(_)) {
                        [Some(Mode::Light), Some(Mode::Pro), None].map(Cmd::ViewTarget)
                    } else if matches!(cmd, Cmd::Theme(_)) {
                        [Theme::System, Theme::Light, Theme::Dark].map(Cmd::Theme)
                    } else {
                        [Accent::System, Accent::NoteXX, Accent::Custom].map(Cmd::Accent)
                    };
                    let height = p(28).min(card.h - p(8));
                    for (j, choice) in choices.into_iter().enumerate() {
                        self.add(
                            choice,
                            Rect::new(
                                card.right() - p(16) - (3 - j as i32) * tw,
                                card.mid_y() - height / 2,
                                tw,
                                height,
                            ),
                        );
                    }
                }
                Cmd::CheckUpdate => self.add(
                    cmd,
                    Rect::new(card.right() - p(136), card.mid_y() - p(16), p(120), p(32)),
                ),
                _ => self.add(cmd, card),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_drop_slots_include_gaps_but_never_follow_settings_or_caption_buttons() {
        for dpi in [96, 120, 144, 192, 240] {
            let scale = Scale(dpi);
            let mut d = Display {
                tabs: vec![TabFace::default(); 4],
                settings_open: true,
                ..Default::default()
            };
            let l = Layout::build(scale.px(1130), scale.px(580), scale, &d);
            let tab = l.button(Cmd::Tab(1)).unwrap();
            let slot = |x, from| l.light_target(x, tab.mid_y(), from, 3);
            assert_eq!(slot(tab.x - 1, Some(0)), Some(TabTarget::Insert(1)));
            assert_eq!(slot(tab.x + 8, Some(0)), Some(TabTarget::Insert(2)));
            assert_eq!(slot(tab.x + 8, None), Some(TabTarget::Insert(1)));
            assert_eq!(slot(tab.mid_x(), Some(0)), Some(TabTarget::Insert(2)));
            assert_eq!(slot(tab.mid_x(), Some(2)), Some(TabTarget::Insert(1)));
            let close = l.button(Cmd::CloseTab(1)).unwrap();
            assert_eq!(slot(close.mid_x(), None), Some(TabTarget::Insert(2)));
            assert_eq!(
                slot(l.button(Cmd::New).unwrap().mid_x(), None),
                Some(TabTarget::Insert(3))
            );
            assert_eq!(slot(l.button(Cmd::Minimize).unwrap().x, None), None);
            assert_eq!(l.tab_marker(1).unwrap().mid_x(), tab.x);
            let (x, y) = (l.editor.mid_x(), l.editor.mid_y());
            assert_eq!(l.light_target(x, y, Some(0), 3), None);
            assert_eq!(l.light_target(x, y, None, 3), Some(TabTarget::Insert(3)));
            let pro = l.button(Cmd::OpenPro).unwrap();
            assert_eq!(
                l.light_target(pro.mid_x(), pro.mid_y(), Some(0), 3),
                Some(TabTarget::OpenPro)
            );

            d.tabs.resize(20, TabFace::default());
            d.tab_start = Some(7);
            let l = Layout::build(scale.px(560), scale.px(440), scale, &d);
            let (start, tab) = l.visible_tabs().next().unwrap();
            assert_eq!(start, 7);
            assert_eq!(
                l.light_target(tab.x, tab.mid_y(), None, 19),
                Some(TabTarget::Insert(7))
            );
        }
    }

    #[test]
    fn document_first_caption_and_settings_fit_across_dpis() {
        for dpi in [96, 120, 144, 168, 192, 240, 288] {
            let scale = Scale(dpi);
            for (width, height) in [
                (500, 320),
                (501, 330),
                (612, 404),
                (720, 480),
                (1040, 710),
                (1920, 1080),
            ] {
                for page in [
                    SettingsPage::General,
                    SettingsPage::View,
                    SettingsPage::Info,
                    SettingsPage::Fonts,
                    SettingsPage::Associations,
                ] {
                    let font_page = page == SettingsPage::Fonts;
                    let d = Display {
                        tabs: vec![TabFace::default()],
                        panel: true,
                        page,
                        ..Default::default()
                    };
                    let l = Layout::build(scale.px(width), scale.px(height), scale, &d);
                    assert_eq!(l.button(Cmd::Tab(0)).unwrap().x, scale.px(10));
                    assert_eq!(
                        l.cards.len(),
                        if font_page {
                            2
                        } else if page == SettingsPage::Associations {
                            1
                        } else {
                            page.rows().len()
                        }
                    );
                    for c in &l.cards {
                        assert!(
                            c.y >= l.title.bottom() && c.bottom() <= l.area.h && c.w > 0 && c.h > 0
                        );
                    }
                    for &(cmd, rect) in &l.buttons {
                        assert!(
                            rect.x >= 0 && rect.right() <= l.area.w && rect.bottom() <= l.area.h
                        );
                        assert_eq!(l.hit(rect.mid_x(), rect.mid_y()), Some(cmd));
                    }
                    for item in SettingsPage::NAV {
                        let button = l.button(Cmd::Settings(item)).unwrap();
                        assert_eq!(button.x, scale.px(6));
                        assert_eq!(button.w, scale.px(if width < 690 { 40 } else { 205 }));
                        assert!(button.right() < l.cards[0].x);
                    }
                    assert_eq!(
                        l.button(Cmd::Back).unwrap().y - l.title.bottom(),
                        scale.px(6)
                    );
                    let info = l.button(Cmd::Settings(SettingsPage::Info)).unwrap();
                    let view = l.button(Cmd::Settings(SettingsPage::View)).unwrap();
                    assert_eq!(l.area.bottom() - info.bottom(), scale.px(6));
                    assert!(info.y > view.bottom());
                    for card in &l.cards {
                        let left = card.x - view.right();
                        let right = l.area.right() - card.right();
                        assert!((left - right).abs() <= 1);
                    }
                    if page == SettingsPage::View {
                        for mode in [Accent::System, Accent::NoteXX, Accent::Custom] {
                            let r = l.button(Cmd::Accent(mode)).unwrap();
                            let margin = scale.px(3);
                            assert!(
                                r.y - margin >= l.cards[2].y
                                    && r.bottom() + margin <= l.cards[2].bottom()
                            );
                        }
                    }
                    if font_page {
                        let mut right = l.cards[0].x;
                        for cmd in [
                            Cmd::FontFamily,
                            Cmd::FontStyle,
                            Cmd::FontStep(-1),
                            Cmd::FontSize,
                            Cmd::FontStep(1),
                        ] {
                            let rect = l.button(cmd).unwrap();
                            assert!(rect.x >= right && rect.right() <= l.cards[0].right());
                            right = rect.right();
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn active_tab_visible_and_toolbar_does_not_overlap() {
        for dpi in [96, 120, 144, 192, 240] {
            let scale = Scale(dpi);
            for width in (500..1550).step_by(7) {
                let d = Display {
                    tabs: vec![TabFace::default(); 35],
                    active: 22,
                    view: View::Write,
                    search: Search::Replace,
                    ..Default::default()
                };
                let l = Layout::build(scale.px(width), scale.px(420), scale, &d);
                assert!(l.button(Cmd::Tab(22)).is_some());
                assert!(
                    l.button(Cmd::Show(Menu::Tabs)).unwrap().right()
                        < l.button(Cmd::Minimize).unwrap().x
                );
                for &(cmd, r) in &l.buttons {
                    assert!(
                        r.x >= 0 && r.right() <= l.area.w && r.h > 0 && r.w > 0,
                        "{dpi} {width} {cmd:?} {r:?}"
                    );
                    assert!(cmd.allowed(Mode::Light));
                    if l.toolbar.hit(r.mid_x(), r.mid_y()) {
                        assert_eq!(l.hit(r.mid_x(), r.mid_y()), Some(cmd));
                    }
                }
                assert!(l.button(Cmd::OpenPro).is_some());
                assert_eq!(l.modes, Rect::default());
                assert_eq!(l.editor.w, l.area.w);
                assert_eq!(l.preview, Rect::default());
            }
        }
    }

    #[test]
    fn sidebar_grips_resize_independently_and_leave_room_for_editor() {
        let mut d = Display {
            pro: Some(NotebookView {
                navigation: crate::navigation::Navigation {
                    widths: [211, 275],
                    ..Default::default()
                },
                note: Some("제목".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let l = Layout::build(1120, 650, Scale(96), &d);
        assert_eq!(l.hit(211, 260), Some(Cmd::BooksDivider));
        assert_eq!(l.hit(486, 260), Some(Cmd::NotesDivider));
        d.pro.as_mut().unwrap().navigation.widths = [i32::MAX, i32::MAX];
        let l = Layout::build(860, 500, Scale(96), &d);
        assert!(l.body.w >= 380 && l.panes.title_field.w > 0);
        assert!(l.panes.book_list.x >= PRO_BORDER);
        assert!(l.panes.book_list.right() < l.panes.books.right());
        assert!(l.panes.note_list.right() < l.panes.notes.right());
        assert!(l.button(Cmd::Show(Menu::Heading)).is_some());
        assert!(l.button(Cmd::Mark(Mark::Bold)).is_some());
        assert!(l.button(Cmd::Show(Menu::Format)).is_some());
    }

    #[test]
    fn stacked_lists_have_separate_grips_and_keep_controls_in_their_own_pane() {
        let mut d = Display {
            pro: Some(NotebookView {
                navigation: crate::navigation::Navigation {
                    stacked: true,
                    stack_width: 245,
                    book_height: 185,
                    ..Default::default()
                },
                note: Some("노트".into()),
                filtering: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        for scale in [Scale(96), Scale(144), Scale(192)] {
            let l = Layout::build(scale.px(800), scale.px(550), scale, &d);
            let p = &l.panes;
            assert_eq!(p.books.bottom(), p.notes.y);
            assert_eq!(p.books.w, p.notes.w);
            assert_eq!(p.books.w, l.body.x);
            assert_eq!(
                l.hit(p.books.mid_x(), p.books.bottom()),
                Some(Cmd::BooksDivider)
            );
            assert_eq!(
                l.hit(p.notes.right(), p.notes.mid_y()),
                Some(Cmd::NotesDivider)
            );
            assert!(p.book_list.bottom() < p.notes.y && p.filter.bottom() < p.note_list.y);
            assert!(l.button(Cmd::Library(Lib::NewNote)).unwrap().y > p.notes.y);
            assert!(p.note_list.h > 0 && p.note_list.bottom() == l.status.y);
            let narrow = Layout::build(scale.px(550), scale.px(550), scale, &d);
            assert!(narrow.button(Cmd::Show(Menu::Books)).is_some());
        }
        d.pro.as_mut().unwrap().collapsed = true;
        assert_eq!(Layout::build(1100, 550, Scale(96), &d).panes.books.w, 0);
    }

    #[test]
    fn pro_menus_leave_room_to_drag_and_empty_books_need_no_editor_toolbar() {
        for dpi in [96, 120, 144, 168, 192, 240, 288] {
            let scale = Scale(dpi);
            for width in [500, 579, 580, 679, 680, 860, 1280] {
                let d = Display {
                    pro: Some(NotebookView::default()),
                    ..Default::default()
                };
                let l = Layout::build(scale.px(width), scale.px(330), scale, &d);
                let mut right = l.button(Cmd::Library(Lib::Sidebar)).unwrap().right();
                for menu in [Menu::File, Menu::Edit, Menu::View] {
                    let cmd = Cmd::Show(menu);
                    let r = l.button(cmd).unwrap();
                    assert!(r.x >= right && r.bottom() <= l.title.bottom());
                    assert_eq!(l.toolbar_at(r.mid_x(), r.mid_y()), Some(cmd));
                    right = r.right();
                }
                let light = l.button(Cmd::NewWindow).unwrap();
                assert!(light.x - right >= scale.px(40));
                assert_eq!(l.hit((right + light.x) / 2, l.title.mid_y()), None);
                assert_eq!(l.toolbar_at(light.mid_x(), light.mid_y()), None);
                assert_eq!(l.toolbar.h, 0);
                assert_eq!(l.body.y, l.panes.heading.bottom() + 1);
                assert_eq!(l.panes.title_field, Rect::default());
                assert_eq!(l.save_status, Rect::default());
                for cmd in [Cmd::Panel, Cmd::Library(Lib::Filter)] {
                    let r = l.button(cmd).unwrap();
                    assert_eq!(l.hit(r.mid_x(), r.mid_y()), Some(cmd));
                    if let Some(notes) = l.button(Cmd::Show(Menu::Notes)) {
                        assert!(notes.right() <= r.x);
                    }
                }
            }
        }
    }

    #[test]
    fn pro_has_no_tabs_and_splits_only_the_document_at_all_widths() {
        for dpi in [96, 120, 144, 168, 192, 240, 288] {
            let scale = Scale(dpi);
            for width in (500..1550).step_by(7) {
                let d = Display {
                    pro: Some(NotebookView {
                        note: Some("한글".into()),
                        filtering: true,
                        ..Default::default()
                    }),
                    view: View::Split,
                    search: Search::Replace,
                    ..Default::default()
                };
                let l = Layout::build(scale.px(width), scale.px(330), scale, &d);
                assert_eq!(l.toolbar.x, l.body.x);
                let encoding = l.button(Cmd::Show(Menu::Encoding)).unwrap();
                assert_eq!(encoding.right(), l.save_status.x);
                assert_eq!(l.save_status.right(), l.status.right() - scale.px(7));
                assert_eq!(l.save_status.bottom(), l.status.bottom());
                assert_eq!(
                    l.panes.title_field.right(),
                    l.body.right() - scale.px(38) + scale.px(19)
                );
                assert_eq!(l.toolbar.w, l.body.w);
                assert_eq!(l.toolbar.y, l.panes.heading.bottom());
                assert_eq!(l.toolbar.bottom() + 1, l.body.y);
                assert!(l.panes.title_field.bottom() <= l.toolbar.y);
                assert!(l.button(Cmd::Show(Menu::Note)).is_none());
                assert!(l.button(Cmd::Library(Lib::OpenFolder)).is_none());
                assert!(l.button(Cmd::Library(Lib::Refresh)).is_none());
                for &(cmd, r) in &l.buttons {
                    assert!(cmd.allowed(Mode::Pro), "{cmd:?}");
                    if matches!(cmd, Cmd::View(_)) {
                        assert_eq!(r.w, scale.px(35));
                    }
                    if l.toolbar.hit(r.mid_x(), r.mid_y()) {
                        assert_eq!(r.mid_y(), l.toolbar.mid_y(), "{dpi} {width} {cmd:?}");
                    }
                    assert!(
                        r.x >= 0 && r.right() <= l.area.w && r.h > 0 && r.w > 0,
                        "{dpi} {width} {cmd:?} {r:?}"
                    );
                    if matches!(
                        cmd,
                        Cmd::Mark(_) | Cmd::Show(Menu::Heading | Menu::List | Menu::Format)
                    ) {
                        assert!(
                            r.x >= l.toolbar.x
                                && r.y >= l.toolbar.y
                                && r.bottom() <= l.toolbar.bottom()
                        );
                        assert_eq!(l.toolbar_at(r.mid_x(), r.mid_y()), Some(cmd));
                        assert!(r.right() <= l.modes.x, "{dpi} {width} {cmd:?}");
                    }
                    if cmd != Cmd::Divider {
                        assert_eq!(
                            l.hit(r.mid_x(), r.mid_y()),
                            Some(cmd),
                            "{dpi} {width} {cmd:?}"
                        );
                    }
                }
                if width < 860 {
                    assert_eq!(l.body.x, 0);
                    assert!(l.button(Cmd::Show(Menu::Books)).is_some());
                    assert!(l.button(Cmd::Show(Menu::Notes)).is_some());
                } else {
                    assert!(l.panes.book_list.w > 0 && l.panes.note_list.w > 0);
                    assert_eq!(l.panes.books.y, l.title.bottom());
                    assert_eq!(l.panes.book_list.bottom(), l.status.y);
                    assert_eq!(l.body.x, l.panes.notes.right());
                }
                assert!(l.overlay.x >= l.body.x && l.overlay.bottom() <= l.status.y);
                assert!((l.editor.w - l.preview.w).abs() <= 2);
                assert!(l.editor.right() < l.preview.x);
            }
        }
    }
}
