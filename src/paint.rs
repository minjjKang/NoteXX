mod library;
mod switches;
use crate::{
    accent::Accent,
    command::{Cmd, Menu, Mode, Search, SettingsPage, View},
    document::wide,
    layout::{Display, Layout, Rect, Scale, TabTarget},
    markdown::Mark,
    settings::Theme,
};
pub use library::draw_row;
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::HWND, Graphics::Gdi::*, UI::Input::KeyboardAndMouse::GetFocus,
};

pub(crate) const fn rgb(value: u32) -> u32 {
    value.swap_bytes() >> 8
}
#[derive(Clone, Copy)]
pub struct Palette {
    pub ink: u32,
    pub paper: u32,
    pub dim: u32,
    pub field: u32,
    title: u32,
    settings: u32,
    pub base: u32,
    pub hover: u32,
    pub pressed: u32,
    pub line: u32,
    pub accent: u32,
    pub soft: u32,
    switch: u32,
    selected: u32,
    pub muted: u32,
}
impl Palette {
    pub fn new(dark: bool) -> Self {
        Self::with_colors(dark, crate::accent::colors(dark))
    }
    pub fn for_display(d: &Display) -> Self {
        Self::with_colors(
            d.dark,
            d.applied_accent
                .unwrap_or_else(|| crate::accent::colors(d.dark)),
        )
    }
    fn with_colors(dark: bool, colors: crate::accent::Colors) -> Self {
        if dark {
            Self {
                ink: rgb(0xeff2f4),
                paper: rgb(0x202124),
                dim: rgb(0xb6bec6),
                field: rgb(0x37393c),
                title: rgb(0x191b1f),
                settings: rgb(0x202124),
                base: rgb(0x292b2f),
                hover: rgb(0x393d41),
                pressed: rgb(0x43494f),
                line: rgb(0x414449),
                accent: rgb(colors.accent),
                soft: rgb(colors.soft),
                switch: rgb(0x202225),
                selected: rgb(0x3e474c),
                muted: rgb(0x8d969f),
            }
        } else {
            Self {
                ink: rgb(0x202328),
                paper: rgb(0xffffff),
                dim: rgb(0x545c64),
                field: rgb(0xffffff),
                title: rgb(0xe8edf2),
                settings: rgb(0xf4f5f7),
                base: rgb(0xf9fafb),
                hover: rgb(0xeceff2),
                pressed: rgb(0xdde4e9),
                line: rgb(0xe0e4e7),
                accent: rgb(colors.accent),
                soft: rgb(colors.soft),
                switch: rgb(0xeceff1),
                selected: rgb(0xffffff),
                muted: rgb(0x717980),
            }
        }
    }
}

pub struct Fonts {
    pub text: HFONT,
    medium: HFONT,
    pub small: HFONT,
    pub title: HFONT,
    mark: HFONT,
    emoji: HFONT,
    pub icon: HFONT,
    tiny: HFONT,
    caption: HFONT,
    pub large: HFONT,
    pub bold: HFONT,
    italic: HFONT,
    strike: HFONT,
}
impl Fonts {
    pub fn new(s: Scale) -> Self {
        let create = |name: &str, size: i32, weight: i32, i: bool, strike: bool| unsafe {
            CreateFontW(
                -s.px(size),
                0,
                0,
                0,
                weight,
                i as u32,
                0,
                strike as u32,
                DEFAULT_CHARSET as u32,
                0,
                0,
                CLEARTYPE_QUALITY as u32,
                0,
                wide(name).as_ptr(),
            )
        };
        let ui = |size, weight| create("Segoe UI", size, weight, false, false);
        let icon = |size| create("Segoe Fluent Icons", size, 400, false, false);
        Self {
            text: ui(14, 400),
            medium: ui(14, 600),
            small: ui(12, 400),
            title: ui(24, 600),
            mark: ui(16, 600),
            emoji: create("Segoe UI Emoji", 17, 400, false, false),
            icon: icon(16),
            tiny: icon(10),
            caption: icon(12),
            large: icon(20),
            bold: ui(17, 700),
            italic: create("Georgia", 18, 400, true, false),
            strike: create("Segoe UI", 16, 500, false, true),
        }
    }
}
impl Drop for Fonts {
    fn drop(&mut self) {
        for f in [
            self.text,
            self.medium,
            self.small,
            self.title,
            self.mark,
            self.emoji,
            self.icon,
            self.tiny,
            self.caption,
            self.large,
            self.bold,
            self.italic,
            self.strike,
        ] {
            unsafe {
                DeleteObject(f);
            }
        }
    }
}

pub struct PaintState<'a> {
    pub layout: &'a Layout,
    pub display: &'a Display,
    pub fonts: &'a Fonts,
    pub hover: Option<Cmd>,
    pub pressed: Option<Cmd>,
    pub dragging: bool,
    pub dragging_note: Option<usize>,
    pub tab_target: Option<TabTarget>,
    pub focus: Option<Cmd>,
    pub maximized: bool,
    pub query: HWND,
    pub replacement: HWND,
    pub filter: HWND,
}

struct Canvas<'a> {
    dc: HDC,
    colors: Palette,
    ui: &'a PaintState<'a>,
}

pub fn paint(hwnd: HWND, ui: &PaintState<'_>, overlay: bool, border: i32) {
    // Only allocate a bitmap for the invalidated region. A cursor move normally
    // touches just the status line, even on a maximized high-DPI display.
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dest = BeginPaint(hwnd, &mut ps);
        let r = ps.rcPaint;
        let (width, height) = (r.right - r.left, r.bottom - r.top);
        if width > 0 && height > 0 && !dest.is_null() {
            let mem = CreateCompatibleDC(dest);
            let bitmap = CreateCompatibleBitmap(dest, width, height);
            let buffered = !mem.is_null() && !bitmap.is_null();
            let dc = if buffered { mem } else { dest };
            let old = if buffered {
                SelectObject(mem, bitmap)
            } else {
                null_mut()
            };
            let saved = SaveDC(dc);
            let origin = if overlay {
                ui.layout.overlay
            } else {
                Rect::default()
            };
            SetViewportOrgEx(
                dc,
                -origin.x - if buffered { r.left } else { 0 },
                -origin.y - if buffered { r.top } else { 0 },
                null_mut(),
            );
            scene(dc, ui, overlay, border, r.top, r.bottom);
            RestoreDC(dc, saved);
            if buffered {
                BitBlt(dest, r.left, r.top, width, height, mem, 0, 0, SRCCOPY);
                SelectObject(mem, old);
            }
            if !bitmap.is_null() {
                DeleteObject(bitmap);
            }
            if !mem.is_null() {
                DeleteDC(mem);
            }
        }
        EndPaint(hwnd, &ps);
    }
}

pub unsafe fn scene(
    dc: HDC,
    ui: &PaintState<'_>,
    overlay: bool,
    border: i32,
    top: i32,
    bottom: i32,
) {
    SetBkMode(dc, TRANSPARENT as i32);
    SelectObject(dc, GetStockObject(NULL_PEN));
    SelectObject(dc, GetStockObject(DC_BRUSH));
    let canvas = Canvas {
        dc,
        colors: Palette::for_display(ui.display),
        ui,
    };
    if overlay {
        canvas.search_overlay();
    } else {
        canvas.scene(top, bottom, border);
    }
}

impl Canvas<'_> {
    fn px(&self, n: i32) -> i32 {
        self.ui.layout.scale.px(n)
    }
    fn rect(&self, r: Rect, color: u32) {
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        unsafe {
            SetDCBrushColor(self.dc, color);
            FillRect(self.dc, &r.raw(), GetStockObject(DC_BRUSH));
        }
    }
    fn round(&self, r: Rect, radius: i32, color: u32) {
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        unsafe {
            SetDCBrushColor(self.dc, color);
            let diameter = self.px(radius * 2).min(r.w).min(r.h);
            RoundRect(
                self.dc,
                r.x,
                r.y,
                r.right() + 1,
                r.bottom() + 1,
                diameter,
                diameter,
            );
        }
    }
    fn text(&self, r: Rect, s: &str, font: HFONT, color: u32, align: u32) {
        if s.is_empty() || r.w <= 0 || r.h <= 0 {
            return;
        }
        let t = wide(s);
        unsafe {
            SelectObject(self.dc, font);
            SetTextColor(self.dc, color);
            DrawTextW(
                self.dc,
                t.as_ptr(),
                (t.len() - 1) as i32,
                &mut r.raw(),
                align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
        }
    }
    fn center(&self, r: Rect, s: &str, font: HFONT, color: u32) {
        // The Pro toolbar mixes text, punctuation and Fluent icons. Center the
        // visible glyph instead of each font's differently sized line box.
        if self.ui.display.pro.is_some() && self.ui.layout.toolbar.hit(r.mid_x(), r.mid_y()) {
            let mut units = s.encode_utf16();
            if let (Some(ch), None) = (units.next(), units.next()) {
                let mut metrics = GLYPHMETRICS::default();
                let mut text = TEXTMETRICW::default();
                let mut matrix = MAT2::default();
                matrix.eM11.value = 1;
                matrix.eM22.value = 1;
                unsafe {
                    SelectObject(self.dc, font);
                    if GetGlyphOutlineW(
                        self.dc,
                        ch.into(),
                        GGO_METRICS,
                        &mut metrics,
                        0,
                        null_mut(),
                        &matrix,
                    ) != GDI_ERROR as u32
                        && GetTextMetricsW(self.dc, &mut text) != 0
                    {
                        let x =
                            r.mid_x() - metrics.gmBlackBoxX as i32 / 2 - metrics.gmptGlyphOrigin.x;
                        let y = r.mid_y() - metrics.gmBlackBoxY as i32 / 2
                            + metrics.gmptGlyphOrigin.y
                            - text.tmAscent;
                        SetTextColor(self.dc, color);
                        TextOutW(self.dc, x, y, &ch, 1);
                        return;
                    }
                }
            }
        }
        self.text(r, s, font, color, DT_CENTER);
    }
    fn icon(&self, r: Rect, s: &str, color: u32) {
        self.center(r, s, self.ui.fonts.icon, color);
    }
    fn small_arrow(&self, r: Rect, color: u32) {
        self.center(
            Rect::new(r.right() - self.px(18), r.y, self.px(14), r.h),
            "\u{e70d}",
            self.ui.fonts.tiny,
            color,
        );
    }
    fn search_overlay(&self) {
        let ui = self.ui;
        let (l, c, p) = (ui.layout, self.colors, |i| self.px(i));
        let r = l.overlay;
        self.round(r, 10, c.muted);
        self.round(r.inset(1, 1), 9, c.base);
        let focus = unsafe { GetFocus() };
        for (field, hwnd) in [(l.find_box, ui.query), (l.replace_box, ui.replacement)] {
            if field.w == 0 {
                continue;
            }
            self.round(field, 5, c.line);
            self.round(field.inset(1, 1), 5, c.field);
            let active = focus == hwnd;
            let h = if active { p(2) } else { 1 };
            self.rect(
                Rect::new(field.x + p(2), field.bottom() - h, field.w - p(4), h),
                if active { c.accent } else { c.muted },
            );
        }
        self.icon(
            Rect::new(l.find_box.x + p(5), l.find_box.y, p(26), l.find_box.h),
            "\u{e721}",
            c.dim,
        );
        for &(cmd, b) in &l.buttons {
            if b.y >= r.y && b.bottom() <= r.bottom() {
                self.button(cmd, b);
            }
        }
    }
    fn scene(&self, top: i32, bottom: i32, border: i32) {
        let ui = self.ui;
        let (l, d, f, c, p) = (ui.layout, ui.display, ui.fonts, self.colors, |i| self.px(i));
        self.rect(l.area, if d.panel { c.settings } else { c.paper });
        if top < l.title.bottom() {
            self.rect(l.title, c.title);
            if d.pro.is_some() {
                self.pro_title();
            }
        }
        if d.panel {
            self.settings();
        } else {
            if l.toolbar.h > 0 && top < l.toolbar.bottom() {
                self.rect(l.toolbar, c.base);
                for &r in &l.separators {
                    self.rect(r, c.line);
                }
                self.round(l.modes, 7, c.switch);
            }
            self.rect(
                Rect::new(l.toolbar.x, l.toolbar.bottom(), l.toolbar.w, 1),
                c.line,
            );
            if let Some(pro) = &d.pro {
                self.library(pro);
            }
            if bottom >= l.status.y {
                let r = l.status;
                self.rect(r, c.base);
                self.rect(Rect::new(0, r.y, r.w, 1), c.line);
                let right = l.button(Cmd::Show(Menu::Zoom)).map_or(r.w, |r| r.x);
                let (label, width) = match &d.pro {
                    None => ("Light", p(66)),
                    Some(view) => {
                        if view.note.is_some() {
                            self.save_status(view);
                        }
                        (
                            "Markdown",
                            if right >= p(310) && view.note.is_some() {
                                p(96)
                            } else {
                                0
                            },
                        )
                    }
                };
                if width > 0 {
                    self.center(
                        Rect::new(right - width, r.y, width, r.h),
                        label,
                        f.small,
                        c.dim,
                    );
                }
                let left = Rect::new(p(17), r.y, right - width - p(22), r.h);
                let destination = d.pro.as_ref().and_then(|view| match ui.tab_target {
                    Some(TabTarget::Book(i)) => {
                        view.books.get(i).map(|b| b.name.replace('\\', " › "))
                    }
                    Some(TabTarget::Notes) => Some(view.book.clone()),
                    _ => None,
                });
                if let Some(book) = destination {
                    let action = if ui.dragging_note.is_some() {
                        "노트 이동"
                    } else {
                        "새 노트로 이동"
                    };
                    self.text(
                        left,
                        &format!("{action}  ·  {book}"),
                        f.medium,
                        c.accent,
                        DT_LEFT,
                    );
                } else if d.notice.is_empty() {
                    let status = if !d.has_document() {
                        "새 노트  Ctrl+N     ·     새 노트북  Ctrl+Shift+N".into()
                    } else if r.w < p(545) || left.w < p(180) {
                        d.position.clone()
                    } else {
                        format!("{}     ·     {}", d.position, d.count)
                    };
                    self.text(left, &status, f.small, c.dim, DT_LEFT);
                } else {
                    self.text(left, &d.notice, f.small, c.accent, DT_LEFT);
                }
            }
        }
        for &(cmd, r) in &l.buttons {
            if r.y < bottom && r.bottom() > top {
                self.button(cmd, r);
            }
        }
        if let Some(TabTarget::Insert(slot)) = ui.tab_target {
            if let Some(marker) = l.tab_marker(slot) {
                self.round(marker, 2, c.accent);
            }
        }
        if border > 0 {
            let (w, h) = (l.area.w, l.area.h);
            let edge = if d.dark { rgb(0x616369) } else { rgb(0xb0b4bb) };
            for r in [
                Rect::new(0, 0, w, border),
                Rect::new(0, h - border, w, border),
                Rect::new(0, 0, border, h),
                Rect::new(w - border, 0, border, h),
            ] {
                self.rect(r, edge);
            }
        }
    }

    fn settings(&self) {
        let ui = self.ui;
        let (l, d, f, c, p) = (ui.layout, ui.display, ui.fonts, self.colors, |i| self.px(i));
        let Some(back) = l.button(Cmd::Back) else {
            return;
        };
        let first = l.cards[0];
        let nav = l.button(Cmd::Settings(SettingsPage::General)).unwrap();
        if nav.w > p(50) {
            self.text(
                Rect::new(back.right() + p(6), back.y, nav.w - back.w - p(6), back.h),
                "설정",
                f.bold,
                c.ink,
                DT_LEFT,
            );
        }
        self.text(
            Rect::new(first.x, back.y, first.w - p(120), back.h),
            match (d.page, d.view_target) {
                (SettingsPage::Fonts, Some(Mode::Light)) => "글꼴 · Light",
                (SettingsPage::Fonts, Some(Mode::Pro)) => "글꼴 · Pro",
                (SettingsPage::Fonts, None) => "글꼴 · 둘 다",
                (SettingsPage::View, None) if d.settings.light != d.settings.pro => {
                    match d.mode() {
                        Mode::Light => "보기 · Light 기준 표시",
                        Mode::Pro => "보기 · Pro 기준 표시",
                    }
                }
                _ => d.page.label(),
            },
            f.title,
            c.ink,
            DT_LEFT,
        );
        if d.page == SettingsPage::Associations {
            self.round(first, 6, c.line);
            self.round(first.inset(1, 1), 5, if d.dark { c.base } else { c.paper });
            self.text(
                Rect::new(first.x + p(2), first.bottom() + p(6), first.w, p(24)),
                "선택한 형식을 등록한 뒤 Windows에서 기본 앱을 지정하세요.",
                f.small,
                c.dim,
                DT_LEFT,
            );
            return;
        }
        if d.page == SettingsPage::Fonts {
            self.font_settings();
            return;
        }
        for (&cmd, &r) in d.page.rows().iter().zip(&l.cards) {
            let (glyph, title, hint) = match cmd {
                Cmd::ViewTarget(_) => ("\u{e7f4}", "적용 대상", "변경할 모드를 선택합니다."),
                Cmd::Theme(_) => ("\u{e790}", "앱 테마", "창의 밝기를 선택합니다."),
                Cmd::Accent(_) => ("\u{e771}", "포인트 색상", "배경에 맞춰 밝기를 조절합니다."),
                Cmd::Settings(_) => ("\u{e8d2}", "글꼴", "편집기의 글꼴과 크기를 변경합니다."),
                Cmd::Wrap => (
                    "\u{e8e4}",
                    "자동 줄 바꿈",
                    "긴 줄을 창 너비에 맞춰 표시합니다.",
                ),
                Cmd::DateFormat => (
                    "\u{e787}",
                    "시간/날짜 형식",
                    "F5로 삽입할 형식을 변경합니다.",
                ),
                Cmd::Background => (
                    "\u{e916}",
                    "백그라운드에서 실행",
                    "마지막 창을 닫아도 알림 영역에서 대기합니다.",
                ),
                Cmd::NoteXXAlias => (
                    "\u{e756}",
                    "Win + R에서 notexx 연결",
                    if d.notexx_alias {
                        "현재 실행 중인 NoteXX에 연결되어 있습니다."
                    } else {
                        "현재 경로의 NoteXX를 실행합니다."
                    },
                ),
                Cmd::Alias => (
                    "\u{e70f}",
                    "Win + R에서 notepad 연결",
                    if d.legacy_alias {
                        "기존 연결을 NoteXX로 옮기려면 이 옵션을 켜세요."
                    } else {
                        "Windows 메모장 대신 NoteXX를 실행합니다."
                    },
                ),
                Cmd::Automatic => (
                    "\u{e895}",
                    "자동 업데이트",
                    "GitHub에서 새 버전을 확인합니다.",
                ),
                Cmd::CheckUpdate => (
                    "\u{e946}",
                    "NoteXX",
                    concat!("버전 ", env!("CARGO_PKG_VERSION")),
                ),
                _ => unreachable!(),
            };
            let action =
                matches!(cmd, Cmd::Settings(_) | Cmd::DateFormat) || d.switch(cmd).is_some();
            let hot = action && (ui.hover == Some(cmd) || ui.focus == Some(cmd));
            let bg = if action && ui.pressed == Some(cmd) {
                c.pressed
            } else if hot {
                c.hover
            } else if d.dark {
                c.base
            } else {
                c.paper
            };
            self.round(r, 5, c.line);
            self.round(r.inset(1, 1), 4, bg);
            self.center(
                Rect::new(r.x + p(4), r.y, p(48), r.h),
                glyph,
                f.large,
                c.ink,
            );
            let right = match cmd {
                Cmd::ViewTarget(_) | Cmd::Theme(_) | Cmd::Accent(_) => {
                    let a = l.button(cmd).unwrap();
                    self.round(
                        Rect::new(a.x - p(3), a.y - p(3), 3 * a.w + p(6), a.h + p(6)),
                        7,
                        c.switch,
                    );
                    a.x - p(14)
                }
                Cmd::Settings(_) | Cmd::DateFormat => {
                    let label = if cmd == Cmd::DateFormat {
                        match d.settings.date_format() {
                            "" => "시스템 기본값".to_owned(),
                            pattern => pattern.to_owned(),
                        }
                    } else {
                        let font = d.target_view().font;
                        format!("{}  ·  {} pt", font.name(), font.size)
                    };
                    let width = p(192).min(r.w / 2);
                    self.text(
                        Rect::new(r.right() - p(46) - width, r.y, width, r.h),
                        &label,
                        f.text,
                        c.dim,
                        DT_RIGHT,
                    );
                    self.center(
                        Rect::new(r.right() - p(40), r.y, p(26), r.h),
                        "\u{e76c}",
                        f.caption,
                        c.dim,
                    );
                    r.right() - p(56) - width
                }
                Cmd::CheckUpdate => l.button(cmd).unwrap().x - p(14),
                _ => {
                    let on = d.switch(cmd).unwrap();
                    let pos = d
                        .motion
                        .filter(|m| m.cmd == cmd)
                        .map_or(u8::from(on) as f32, |m| m.position(on));
                    let toggle = Rect::new(r.right() - p(58), r.mid_y() - p(10), p(40), p(20));
                    self.switch(toggle, pos, hot, bg);
                    toggle.x - p(16)
                }
            };
            let x = r.x + p(52);
            let multi = right - x >= p(200) && r.h >= p(50) || cmd == Cmd::CheckUpdate;
            self.text(
                Rect::new(x, r.y, right - x, r.h - if multi { p(19) } else { 0 }),
                title,
                f.text,
                c.ink,
                DT_LEFT,
            );
            if multi {
                self.text(
                    Rect::new(x, r.y + p(22), right - x, r.h - p(22)),
                    hint,
                    f.small,
                    c.dim,
                    DT_LEFT,
                );
            }
        }
    }

    fn font_settings(&self) {
        let ui = self.ui;
        let (l, f, c, p) = (ui.layout, ui.fonts, self.colors, |i| self.px(i));
        let font = ui.display.target_view().font;
        for &card in &l.cards {
            self.round(card, 5, c.line);
            self.round(
                card.inset(1, 1),
                4,
                if ui.display.dark { c.base } else { c.paper },
            );
        }
        for (cmd, label) in [
            (Cmd::FontFamily, "글꼴"),
            (Cmd::FontStyle, "스타일"),
            (Cmd::FontStep(-1), "크기"),
        ] {
            if let Some(r) = l.button(cmd) {
                self.text(
                    Rect::new(r.x, r.y - p(28), r.w, p(24)),
                    label,
                    f.text,
                    c.ink,
                    DT_LEFT,
                );
            }
        }
        let r = l.cards[1];
        let area = Rect::new(r.x + p(17), r.y + p(33), r.w - p(34), r.h - p(46));
        let mut dpi = l.scale.0;
        // Large type at the minimum window height can exceed the entire card.
        // Only shrink the specimen, and show its scale if it isn't actual size.
        for attempt in 0..2 {
            let sample = font.sample(dpi);
            if sample.is_null() {
                break;
            }
            unsafe {
                let saved = SaveDC(self.dc);
                SelectObject(self.dc, sample);
                let mut metrics = TEXTMETRICW::default();
                GetTextMetricsW(self.dc, &mut metrics);
                let fits = metrics.tmHeight <= area.h || attempt == 1;
                if fits {
                    let example = ["가나다라  AaBbCc  12345", "한글 Aa 123", "가 A 1"]
                        .into_iter()
                        .find(|label| {
                            let text = wide(label);
                            let mut size = windows_sys::Win32::Foundation::SIZE::default();
                            GetTextExtentPoint32W(
                                self.dc,
                                text.as_ptr(),
                                (text.len() - 1) as i32,
                                &mut size,
                            ) != 0
                                && size.cx <= area.w
                        })
                        .unwrap_or("가A");
                    self.center(area, example, sample, c.ink);
                } else {
                    dpi = (dpi * (area.h - 2) / metrics.tmHeight).max(1);
                }
                RestoreDC(self.dc, saved);
                DeleteObject(sample);
                if fits {
                    break;
                }
            }
        }
        let label = if dpi == l.scale.0 {
            "미리 보기".to_string()
        } else {
            format!("미리 보기  ·  {}%", dpi * 100 / l.scale.0)
        };
        self.text(
            Rect::new(r.x + p(17), r.y + p(9), r.w - p(34), p(21)),
            &label,
            f.text,
            c.dim,
            DT_LEFT,
        );
        if l.area.h - r.bottom() >= p(38) {
            self.text(
                Rect::new(r.x + p(2), r.bottom() + p(9), r.w, p(22)),
                "글꼴은 모든 편집 창에 바로 적용되며 파일 내용은 바뀌지 않습니다.",
                f.small,
                c.dim,
                DT_LEFT,
            );
        }
    }

    fn button(&self, cmd: Cmd, r: Rect) {
        let ui = self.ui;
        let (d, f, c, p) = (ui.display, ui.fonts, self.colors, |i| self.px(i));
        let pressed = ui.pressed == Some(cmd);
        let hot = ui.hover == Some(cmd) || ui.focus == Some(cmd);
        let bg = if pressed { c.pressed } else { c.hover };
        let mut ink = c.ink;
        if matches!(cmd, Cmd::CloseWindow | Cmd::Minimize | Cmd::Maximize) {
            if hot {
                let color = if cmd == Cmd::CloseWindow {
                    ink = rgb(0xffffff);
                    if pressed {
                        rgb(0xc32b35)
                    } else {
                        rgb(0xc42b1c)
                    }
                } else {
                    bg
                };
                self.rect(r, color);
            }
            let glyph = match cmd {
                Cmd::Minimize => "\u{e921}",
                Cmd::Maximize if ui.maximized => "\u{e923}",
                Cmd::Maximize => "\u{e922}",
                _ => "\u{e8bb}",
            };
            self.center(r, glyph, f.caption, ink);
            return;
        }
        if hot
            && !matches!(
                cmd,
                Cmd::Tab(_)
                    | Cmd::Wrap
                    | Cmd::DateFormat
                    | Cmd::Background
                    | Cmd::Automatic
                    | Cmd::Alias
                    | Cmd::NoteXXAlias
                    | Cmd::Settings(_)
                    | Cmd::Divider
                    | Cmd::BooksDivider
                    | Cmd::NotesDivider
            )
        {
            self.round(r.inset(1, 1), 5, bg);
        }
        match cmd {
            Cmd::Tab(index) => {
                let tab = &d.tabs[index];
                let active = index == d.active;
                if pressed && ui.dragging {
                    self.round(r.inset(1, p(2)), 7, c.soft);
                } else if active {
                    let surface = if d.panel { c.settings } else { c.base };
                    self.round(r, 9, surface);
                    self.rect(
                        Rect::new(r.x, r.mid_y(), r.w, r.bottom() - r.mid_y()),
                        surface,
                    );
                } else if hot || ui.hover == Some(Cmd::CloseTab(index)) {
                    self.round(r.inset(1, p(2)), 7, bg);
                } else if index + 1 != d.active {
                    self.rect(Rect::new(r.right(), r.y + p(10), 1, r.h - p(20)), c.line);
                }
                self.text(
                    Rect::new(r.x + p(15), r.y, r.w - p(49), r.h),
                    &tab.name,
                    if active { f.medium } else { f.text },
                    if pressed && ui.dragging {
                        c.accent
                    } else if active {
                        c.ink
                    } else {
                        c.dim
                    },
                    DT_LEFT,
                );
            }
            Cmd::CloseTab(i) => {
                if d.tabs[i].dirty && !hot {
                    self.round(
                        Rect::new(r.mid_x() - p(4), r.mid_y() - p(4), p(8), p(8)),
                        4,
                        c.accent,
                    );
                } else {
                    self.center(r, "\u{e8bb}", f.tiny, c.dim);
                }
            }
            Cmd::New => self.icon(r, "\u{e710}", ink),
            Cmd::Open => self.icon(r, "\u{e838}", ink),
            Cmd::Save => self.icon(r, "\u{e74e}", ink),
            Cmd::NewWindow if d.pro.is_none() => self.icon(r, "\u{e78b}", ink),
            Cmd::NewWindow
            | Cmd::OpenPro
            | Cmd::Library(_)
            | Cmd::Show(Menu::Book | Menu::Books | Menu::Notes) => {
                self.library_button(cmd, r, hot, pressed)
            }
            Cmd::Settings(page) if page != SettingsPage::Fonts => {
                let selected =
                    page == d.page || (page == SettingsPage::View && d.page == SettingsPage::Fonts);
                if selected || hot {
                    self.round(
                        r,
                        5,
                        if pressed {
                            c.pressed
                        } else if hot {
                            c.hover
                        } else if d.dark {
                            c.base
                        } else {
                            c.soft
                        },
                    );
                }
                if selected {
                    self.round(Rect::new(r.x, r.mid_y() - p(8), p(3), p(16)), 2, c.accent);
                }
                let glyph = match page {
                    SettingsPage::General => "\u{e713}",
                    SettingsPage::View => "\u{e7f4}",
                    SettingsPage::Info => "\u{e946}",
                    SettingsPage::Associations => "\u{e8a5}",
                    SettingsPage::Fonts => unreachable!(),
                };
                self.icon(Rect::new(r.x, r.y, p(40), r.h), glyph, ink);
                if r.w > p(50) {
                    self.text(
                        Rect::new(r.x + p(42), r.y, r.w - p(48), r.h),
                        page.label(),
                        f.text,
                        ink,
                        DT_LEFT,
                    );
                }
            }
            Cmd::ToggleExtension(index) => {
                let count = d.extensions.iter().filter(|&&on| on).count();
                let total = d.extensions.len();
                let all = format!("전체 선택  ({count}/{total})");
                let (label, checked, mixed) = match index {
                    Some(i) => (crate::associations::EXTENSIONS[i], d.extensions[i], false),
                    None => (all.as_str(), count == total, count > 0 && count < total),
                };
                let box_rect = Rect::new(r.x + p(12), r.mid_y() - p(10), p(20), p(20));
                self.round(box_rect, 4, if checked || mixed { c.accent } else { c.dim });
                if checked {
                    self.icon(box_rect, "\u{e73e}", c.paper);
                } else if mixed {
                    self.rect(
                        Rect::new(box_rect.x + p(4), r.mid_y() - p(1), p(12), p(2)),
                        c.paper,
                    );
                } else {
                    self.round(box_rect.inset(p(1), p(1)), 3, c.field);
                }
                self.text(
                    Rect::new(r.x + p(44), r.y, r.w - p(48), r.h),
                    label,
                    if index.is_none() { f.bold } else { f.text },
                    c.ink,
                    DT_LEFT,
                );
            }
            Cmd::Back => self.icon(r, "\u{e72b}", ink),
            Cmd::Panel => self.icon(r, "\u{e713}", ink),
            Cmd::FontReset | Cmd::CheckUpdate | Cmd::FileAssociations => {
                self.round(r, 6, c.line);
                self.round(r.inset(1, 1), 6, if hot { bg } else { c.field });
                self.center(
                    r,
                    if cmd == Cmd::FileAssociations {
                        "적용"
                    } else if cmd == Cmd::CheckUpdate {
                        if d.checking {
                            "확인 중…"
                        } else {
                            "업데이트 확인"
                        }
                    } else {
                        "기본값 복원"
                    },
                    f.text,
                    c.ink,
                );
            }
            Cmd::FontStep(step) => {
                self.round(r.inset(1, 1), 5, if hot { bg } else { c.switch });
                self.center(
                    r,
                    if step > 0 { "\u{e710}" } else { "\u{e738}" },
                    f.caption,
                    c.ink,
                );
            }
            Cmd::FontFamily | Cmd::FontStyle | Cmd::FontSize => {
                let font = d.target_view().font;
                self.round(r, 5, if hot { c.accent } else { c.line });
                self.round(r.inset(1, 1), 5, if pressed { bg } else { c.field });
                self.rect(
                    Rect::new(r.x + p(3), r.bottom() - 1, r.w - p(6), 1),
                    if hot { c.accent } else { c.muted },
                );
                let label = match cmd {
                    Cmd::FontFamily => font.name(),
                    Cmd::FontStyle => font.style.name().to_string(),
                    _ => format!("{} pt", font.size),
                };
                self.text(
                    Rect::new(r.x + p(9), r.y, r.w - p(30), r.h),
                    &label,
                    f.text,
                    ink,
                    DT_LEFT,
                );
                self.small_arrow(r, c.dim);
            }
            Cmd::Show(Menu::File) => self.center(r, "파일", f.text, ink),
            Cmd::Show(Menu::Edit) => self.center(r, "편집", f.text, ink),
            Cmd::Show(Menu::View) => self.center(r, "보기", f.text, ink),
            Cmd::Show(Menu::Tabs) => self.icon(r, "\u{e70d}", ink),
            Cmd::Show(Menu::Format) => self.icon(r, "\u{e712}", ink),
            Cmd::Show(Menu::Heading | Menu::List) => {
                let inner = Rect::new(r.x, r.y, r.w - p(13), r.h);
                if cmd == Cmd::Show(Menu::Heading) {
                    self.center(inner, "H", f.mark, ink);
                } else {
                    self.icon(inner, "\u{e8fd}", ink);
                }
                self.small_arrow(r, c.dim);
            }
            Cmd::Mark(mark) => match mark {
                Mark::Bold => self.center(r, "B", f.bold, ink),
                Mark::Italic => self.center(r, "I", f.italic, ink),
                Mark::Strike => self.center(r, "S", f.strike, ink),
                Mark::Link => self.icon(r, "\u{e71b}", ink),
                Mark::Quote => self.center(r, "“", f.title, ink),
                Mark::Task => self.icon(r, "\u{e73a}", ink),
                Mark::Code => self.icon(r, "\u{e943}", ink),
                _ => (),
            },
            Cmd::View(mode) => {
                let active = mode == d.view;
                if active {
                    self.round(r, 5, c.line);
                    self.round(Rect::new(r.x, r.y, r.w, r.h - 1), 5, c.selected);
                    ink = c.accent;
                } else {
                    ink = c.dim;
                }
                match mode {
                    View::Write => self.icon(r, "\u{e70f}", ink),
                    View::Styled => self.icon(r, "\u{e8d2}", ink),
                    View::Preview => self.icon(r, "\u{e890}", ink),
                    View::Split => {
                        let box_ =
                            Rect::new(r.mid_x() - p(16) / 2, r.mid_y() - p(13) / 2, p(16), p(13));
                        let thick = p(1);
                        let inner = if active {
                            c.selected
                        } else if hot {
                            bg
                        } else {
                            c.switch
                        };
                        self.round(box_, 2, ink);
                        self.round(box_.inset(thick, thick), 1, inner);
                        self.rect(Rect::new(box_.mid_x(), box_.y, thick, box_.h), ink);
                    }
                }
            }
            Cmd::Show(menu @ (Menu::Encoding | Menu::Zoom | Menu::Eol)) => {
                let zoom;
                let label = match menu {
                    Menu::Encoding => d.encoding,
                    Menu::Eol => d.eol,
                    _ => {
                        zoom = format!("{}%", d.current_view().zoom);
                        &zoom
                    }
                };
                self.center(r, label, f.small, c.dim);
                if !hot {
                    self.rect(Rect::new(r.x, r.y + p(7), 1, r.h - p(14)), c.line);
                }
            }
            Cmd::ViewTarget(target) => {
                if d.view_target == target {
                    self.round(r, 5, c.selected);
                    ink = c.accent;
                }
                self.center(
                    r,
                    match target {
                        Some(Mode::Light) => "Light",
                        Some(Mode::Pro) => "Pro",
                        None => "둘 다",
                    },
                    f.text,
                    ink,
                );
            }
            Cmd::Accent(mode) => {
                if d.target_view().accent == mode {
                    self.round(r, 5, c.selected);
                    ink = c.accent;
                }
                let label = match mode {
                    Accent::System => "시스템",
                    Accent::NoteXX => "NoteXX",
                    Accent::Custom => "직접 선택",
                };
                self.center(r, label, f.text, ink);
            }
            Cmd::Theme(theme) => {
                if d.target_view().theme == theme {
                    self.round(r, 5, c.selected);
                    ink = c.accent;
                }
                self.center(
                    r,
                    match theme {
                        Theme::System => "시스템",
                        Theme::Light => "밝게",
                        Theme::Dark => "어둡게",
                    },
                    f.text,
                    ink,
                );
            }
            Cmd::Search(Search::Find) => self.icon(r, "\u{e721}", ink),
            Cmd::Search(Search::Closed) => self.icon(r, "\u{e8bb}", ink),
            Cmd::Search(Search::Replace) => self.icon(
                r,
                if d.search == Search::Replace {
                    "\u{e70e}"
                } else {
                    "\u{e70d}"
                },
                ink,
            ),
            Cmd::Find(back) => self.icon(r, if back { "\u{e74a}" } else { "\u{e74b}" }, ink),
            Cmd::MatchCase => {
                if d.match_case {
                    self.round(r, 5, c.soft);
                    ink = c.accent;
                }
                self.center(r, "Aa", f.medium, ink);
            }
            Cmd::ReplaceOne | Cmd::ReplaceAll => {
                self.round(r, 5, c.line);
                self.round(r.inset(1, 1), 5, if hot { bg } else { c.field });
                self.center(
                    r,
                    if cmd == Cmd::ReplaceAll {
                        "모두 바꾸기"
                    } else {
                        "바꾸기"
                    },
                    f.text,
                    ink,
                );
            }
            Cmd::Divider | Cmd::BooksDivider | Cmd::NotesDivider => {
                let line = if hot || pressed { c.accent } else { c.line };
                if cmd == Cmd::BooksDivider && ui.layout.panes.notes.x == 0 {
                    self.rect(Rect::new(r.x, r.mid_y(), r.w, 1), line);
                } else {
                    self.rect(Rect::new(r.mid_x(), r.y, 1, r.h), line);
                }
            }
            _ => (),
        }
    }
}
