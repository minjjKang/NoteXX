//! Painting shared by the notebook sidebar and its compact selectors.
use super::*;
use crate::notebook::BookIcon;
use crate::{command::LibraryCmd as Lib, layout::NotebookView};
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_SELECTED};

pub fn draw_row(item: &DRAWITEMSTRUCT, ui: &PaintState<'_>, book: bool) {
    let Some(pro) = &ui.display.pro else { return };
    let rows = if book { &pro.books } else { &pro.notes };
    let Some(row) = rows.get(item.itemID as usize) else {
        return;
    };
    let selected = item.itemState & ODS_SELECTED != 0;
    let dc = item.hDC;
    let saved = unsafe {
        let saved = SaveDC(dc);
        SetBkMode(dc, TRANSPARENT as i32);
        SelectObject(dc, GetStockObject(NULL_PEN));
        SelectObject(dc, GetStockObject(DC_BRUSH));
        saved
    };
    let c = Palette::for_display(ui.display);
    let canvas = Canvas { dc, colors: c, ui };
    let p = |v| canvas.px(v);
    let r = item.rcItem;
    let bounds = Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top);
    canvas.rect(bounds, if book { c.base } else { c.paper });
    let area = bounds.inset(p(7), p(2));
    let target = if book {
        ui.tab_target == Some(TabTarget::Book(item.itemID as usize))
    } else {
        ui.dragging_note == Some(item.itemID as usize)
    };
    if target {
        canvas.round(area, 6, c.accent);
        canvas.round(area.inset(p(2), p(2)), 5, c.soft);
    } else if selected {
        canvas.round(area, 6, c.soft);
        canvas.round(
            Rect::new(area.x, area.mid_y() - p(9), p(3), p(18)),
            2,
            c.accent,
        );
    }
    let ink = if selected || target { c.accent } else { c.ink };
    let f = ui.fonts;
    if book {
        let area = row.book_area(bounds, ui.layout.scale);
        if item.itemID > 0 && row.style.divider {
            canvas.rect(
                Rect::new(area.x + p(6), bounds.y, area.w - p(12), p(1)),
                c.dim,
            );
        }
        canvas.book_icon(
            Rect::new(area.x + p(6), area.y, p(25), area.h),
            &row.style.icon,
            if selected || target { ink } else { c.dim },
        );
        let count_width = p(11 + 7 * row.detail.len() as i32);
        canvas.text(
            Rect::new(area.x + p(35), area.y, area.w - p(39) - count_width, area.h),
            row.name.rsplit('\\').next().unwrap(),
            if selected || target { f.medium } else { f.text },
            ink,
            DT_LEFT,
        );
        canvas.text(
            Rect::new(
                area.right() - count_width,
                area.y,
                count_width - p(7),
                area.h,
            ),
            &row.detail,
            f.small,
            c.dim,
            DT_RIGHT,
        );
    } else {
        let x = area.x + p(13);
        let w = area.w - p(24);
        canvas.text(
            Rect::new(x, area.mid_y() - p(23), w, p(24)),
            &row.name,
            f.medium,
            ink,
            DT_LEFT,
        );
        canvas.text(
            Rect::new(x, area.mid_y() + p(2), w, p(20)),
            &row.detail,
            f.small,
            c.dim,
            DT_LEFT,
        );
        if !selected {
            canvas.rect(Rect::new(x, bounds.bottom() - 1, w, 1), c.line);
        }
    }
    unsafe {
        RestoreDC(dc, saved);
    }
}

impl Canvas<'_> {
    fn book_icon(&self, r: Rect, icon: &BookIcon, ink: u32) {
        match icon {
            BookIcon::Default => self.icon(r, "\u{e82d}", ink),
            BookIcon::Emoji(s) => self.text(r, s, self.ui.fonts.emoji, ink, DT_CENTER),
            BookIcon::Color(color) => {
                let radius = self.px(7);
                self.round(
                    Rect::new(
                        r.x + r.w / 2 - radius,
                        r.mid_y() - radius,
                        radius * 2,
                        radius * 2,
                    ),
                    7,
                    rgb(*color),
                );
            }
        }
    }

    pub(super) fn pro_title(&self) {
        let ui = self.ui;
        let (l, f, c, p) = (ui.layout, ui.fonts, self.colors, |n| self.px(n));
        let title = l.title;
        let x = p(if ui.display.panel { 18 } else { 54 });
        self.text(
            Rect::new(x, 0, p(66), title.h),
            "NoteXX",
            f.mark,
            c.ink,
            DT_LEFT,
        );
        if let Some(menu) = l.button(Cmd::Show(Menu::File)).filter(|r| r.x >= p(138)) {
            self.rect(
                Rect::new(menu.x - p(10), title.mid_y() - p(8), 1, p(16)),
                c.muted,
            );
        }
    }

    pub(super) fn save_status(&self, view: &NotebookView) {
        let (c, p) = (self.colors, |n| self.px(n));
        let area = self.ui.layout.save_status;
        let (glyph, label, color) = if view.failed {
            (
                "\u{e7ba}",
                "저장 실패",
                if self.ui.display.dark {
                    rgb(0xffb4a4)
                } else {
                    rgb(0xb02b17)
                },
            )
        } else if view.dirty {
            ("\u{e823}", "저장 대기 중", c.dim)
        } else {
            ("\u{e73e}", "저장됨", c.dim)
        };
        self.rect(Rect::new(area.x, area.mid_y() - p(7), 1, p(14)), c.line);
        let mut size = windows_sys::Win32::Foundation::SIZE::default();
        let font = self.ui.fonts.small;
        let text = wide(label);
        unsafe {
            SelectObject(self.dc, font);
            GetTextExtentPoint32W(self.dc, text.as_ptr(), (text.len() - 1) as i32, &mut size);
        }
        let x = area.right() - p(9) - size.cx;
        self.icon(Rect::new(x - p(24), area.y, p(20), area.h), glyph, color);
        self.text(
            Rect::new(x, area.y, size.cx, area.h),
            label,
            font,
            color,
            DT_LEFT,
        );
    }

    pub(super) fn library(&self, view: &NotebookView) {
        let ui = self.ui;
        let (l, f, c, p) = (ui.layout, ui.fonts, self.colors, |n| self.px(n));
        let panes = &l.panes;
        let b = panes.books;
        let n = panes.notes;
        let head = panes.heading;
        if b.w > 0 {
            self.rect(b, c.base);
            self.text(
                Rect::new(b.x + p(17), b.y, b.w - p(92), head.h),
                "노트북",
                f.mark,
                c.ink,
                DT_LEFT,
            );
            let label = if view.filtering { "결과" } else { "노트" };
            self.text(
                Rect::new(n.x + p(17), n.y, p(40), head.h),
                label,
                f.mark,
                c.ink,
                DT_LEFT,
            );
            self.text(
                Rect::new(n.x + p(57), n.y, n.w - p(160), head.h),
                &view.notes.len().to_string(),
                f.small,
                c.dim,
                DT_LEFT,
            );
            let field = panes.filter;
            let active = unsafe { GetFocus() } == ui.filter;
            self.round(field, 6, if active { c.accent } else { c.line });
            self.round(field.inset(1, 1), 5, c.field);
            self.icon(
                Rect::new(field.x + p(3), field.y, p(26), field.h),
                "\u{e721}",
                c.dim,
            );
            if ui.tab_target == Some(TabTarget::Notes) {
                // The populated list is a child HWND, so draw around it in
                // the pane's gutters instead of painting under its rows.
                let list = panes.note_list;
                let w = p(2);
                self.rect(Rect::new(list.x - w, list.y, w, list.h), c.accent);
                self.rect(Rect::new(list.right(), list.y, w, list.h), c.accent);
                self.rect(
                    Rect::new(list.x - w, list.y - w, list.w + 2 * w, w),
                    c.accent,
                );
            }
            if view.notes.is_empty() {
                let label = if view.filtering {
                    "검색 결과가 없습니다."
                } else {
                    "저장된 노트가 없습니다."
                };
                self.center(
                    Rect::new(n.x, panes.note_list.y + p(12), n.w, p(30)),
                    label,
                    f.small,
                    c.dim,
                );
            }
            if view.note.is_none() {
                self.text(
                    Rect::new(head.x + p(22), head.y, head.w - p(112), head.h),
                    &view.book,
                    f.mark,
                    c.ink,
                    DT_LEFT,
                );
            }
        }
        if view.note.is_none() {
            let body = l.body;
            if body.h >= p(190) {
                self.center(
                    Rect::new(body.x, body.mid_y() - p(86), body.w, p(34)),
                    "\u{e82d}",
                    f.large,
                    c.accent,
                );
            }
            self.center(
                Rect::new(body.x, body.mid_y() - p(40), body.w, p(32)),
                if view.book_empty {
                    "첫 노트를 작성해 보세요"
                } else {
                    "목록에서 노트를 선택해 주세요"
                },
                f.mark,
                c.ink,
            );
        }
    }

    pub(super) fn library_button(&self, cmd: Cmd, r: Rect, hot: bool, pressed: bool) {
        let ui = self.ui;
        let (f, c, p) = (ui.fonts, self.colors, |n| self.px(n));
        let bg = if pressed {
            c.pressed
        } else if hot {
            c.hover
        } else {
            c.base
        };
        let labeled_icon = |glyph: &str, label: &str, color: u32| {
            let icon = Rect::new(r.x + p(7), r.y, p(24), r.h);
            self.icon(icon, glyph, color);
            self.text(
                Rect::new(icon.right() + p(4), r.y, r.w - p(40), r.h),
                label,
                f.medium,
                color,
                DT_LEFT,
            );
        };
        match cmd {
            Cmd::OpenPro if ui.dragging || ui.tab_target == Some(TabTarget::OpenPro) => {
                let ready = ui.tab_target == Some(TabTarget::OpenPro);
                self.round(r, 6, if ready { c.accent } else { c.soft });
                self.center(
                    r,
                    "Pro로 이동",
                    f.medium,
                    if ready { c.paper } else { c.accent },
                );
            }
            Cmd::OpenPro => {
                self.round(r, 6, if hot { c.accent } else { c.soft });
                labeled_icon("\u{e82d}", "Pro 열기", if hot { c.paper } else { c.accent });
            }
            Cmd::NewWindow if r.w < p(50) => self.icon(r, "\u{e78b}", c.ink),
            Cmd::NewWindow => {
                self.round(r, 6, c.line);
                self.round(r.inset(1, 1), 5, bg);
                labeled_icon("\u{e78b}", "새 Light 창", c.ink);
            }
            Cmd::Library(Lib::Sidebar) => self.icon(r, "\u{e700}", c.ink),
            Cmd::Library(Lib::NewBook) => self.icon(r, "\u{e710}", c.ink),
            Cmd::Library(Lib::NewNote) => {
                self.round(r, 6, c.accent);
                if hot {
                    self.round(r.inset(p(2), p(2)), 5, c.soft);
                }
                let label = if ui.tab_target == Some(TabTarget::Notes) && r.w > p(120) {
                    "새 노트로 이동"
                } else if r.w > p(120) {
                    "새 노트   Ctrl+N"
                } else {
                    "새 노트"
                };
                labeled_icon("\u{e710}", label, if hot { c.accent } else { c.paper });
            }
            Cmd::Library(Lib::Filter) => self.icon(r, "\u{e721}", c.ink),
            Cmd::Library(Lib::ClearFilter) => self.center(r, "\u{e8bb}", f.caption, c.dim),
            Cmd::Show(Menu::Book) => self.icon(r, "\u{e712}", c.ink),
            Cmd::Show(Menu::Books | Menu::Notes) => {
                let Some(view) = &ui.display.pro else { return };
                let (glyph, label) = if cmd == Cmd::Show(Menu::Books) {
                    ("\u{e82d}", view.book.as_str())
                } else {
                    ("\u{e8a5}", view.note.as_deref().unwrap_or("노트 선택"))
                };
                self.round(
                    r,
                    6,
                    if ui.tab_target == Some(TabTarget::Notes) {
                        c.soft
                    } else {
                        bg
                    },
                );
                let icon = Rect::new(r.x + p(4), r.y, p(28), r.h);
                if let Some(book) = view
                    .books
                    .get(view.selected)
                    .filter(|_| cmd == Cmd::Show(Menu::Books))
                {
                    self.book_icon(icon, &book.style.icon, c.accent);
                } else {
                    self.icon(icon, glyph, c.accent);
                }
                self.text(
                    Rect::new(r.x + p(35), r.y, r.w - p(58), r.h),
                    label,
                    f.medium,
                    c.ink,
                    DT_LEFT,
                );
                self.small_arrow(r, c.dim);
            }
            _ => (),
        }
    }
}
