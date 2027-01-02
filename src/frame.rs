//! Win32 frame and chrome. Drawing and synchronous hit testing only use a
//! presentation snapshot. Commands that touch documents are dispatched later.
mod pictures;
mod resize;
mod sidebar;
mod tabs;
use crate::{
    command::{Cmd, Menu, Mode, View},
    document::wide,
    edit::{self, Edit},
    event::{invoke, queue, Event},
    layout::{Display, Layout, Rect, Scale, TabTarget, PRO_BORDER},
    paint::{self, Fonts, PaintState, Palette},
    settings::Settings,
    shell,
};
use sidebar::Sidebar;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    io,
    mem::size_of,
    ptr::{null, null_mut},
    rc::Rc,
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::*,
            HiDpi::*,
            Input::KeyboardAndMouse::*,
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
};

const CLASS: *const u16 = w!("NoteXX.Editor.1");
const PREVIEW_TIMER: usize = 1;
const NOTICE_TIMER: usize = 2;
const RESIZE_TIMER: usize = 3;
const NOTE_TIMER: usize = 4;
const DRAG_SCROLL_TIMER: usize = 5;
const SWITCH_TIMER: usize = 6;
thread_local! {
    static FRAMES:RefCell<HashMap<HWND,Rc<Frame>>>=RefCell::new(HashMap::new());
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Arrange {
    Full,
    Search,
    Resize,
}

// Move siblings together so Windows never needs to repaint an intermediate
// layout where the two sides of a divider overlap.
unsafe fn place_children(moves: &[(HWND, Rect, SET_WINDOW_POS_FLAGS)]) {
    if moves.is_empty() {
        return;
    }
    let mut batch = BeginDeferWindowPos(moves.len() as i32);
    for &(h, r, flags) in moves {
        if batch.is_null() {
            break;
        }
        batch = DeferWindowPos(batch, h, null_mut(), r.x, r.y, r.w, r.h, flags);
    }
    if batch.is_null() || EndDeferWindowPos(batch) == 0 {
        for &(h, r, flags) in moves {
            SetWindowPos(h, null_mut(), r.x, r.y, r.w, r.h, flags);
        }
    }
}

pub fn dark(hwnd: HWND) -> bool {
    FRAMES
        .with(|frames| frames.borrow().get(&hwnd).map(|f| f.screen.borrow().dark))
        .unwrap_or_else(|| Settings::load().light.theme.dark())
}

pub fn palette(hwnd: HWND, dark: bool) -> Palette {
    FRAMES.with(|frames| {
        frames
            .borrow()
            .get(&hwnd)
            .map(|f| Palette::for_display(&f.screen.borrow()))
            .unwrap_or_else(|| Palette::new(dark))
    })
}

pub fn register() -> io::Result<()> {
    unsafe {
        let init = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_WIN95_CLASSES,
        };
        InitCommonControlsEx(&init);
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            hInstance: GetModuleHandleW(null()),
            lpfnWndProc: Some(procedure),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hIcon: shell::app_icon(Mode::Light, 48),
            hIconSm: shell::app_icon(Mode::Light, 16),
            ..Default::default()
        };
        let tab = WNDCLASSW {
            hInstance: class.hInstance,
            lpfnWndProc: Some(tabs::host_proc),
            lpszClassName: tabs::HOST_CLASS,
            ..Default::default()
        };
        if RegisterClassExW(&class) == 0 || RegisterClassW(&tab) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

pub struct Frame {
    pub hwnd: HWND,
    pub screen: RefCell<Display>,
    pub layout: RefCell<Layout>,
    pub scale: Cell<Scale>,
    fonts: RefCell<Fonts>,
    editor: Cell<HWND>,
    pub columns: RefCell<edit::Columns>,
    pub pictures: RefCell<edit::Pictures>,
    image_drag: RefCell<Option<pictures::Drag>>,
    editor_host: Cell<HWND>,
    pub composing: Cell<HWND>,
    pub note_save: crate::event::SaveThrottle,
    pub preview: Cell<HWND>,
    pub wheel: Cell<i32>,
    pending_paint: [Cell<HWND>; 2],
    overlay: HWND,
    pub query: HWND,
    pub replacement: HWND,
    pub sidebar: Option<Sidebar>,
    tips: HWND,
    tools: RefCell<Vec<(Vec<u16>, TTTOOLINFOW)>>,
    hover: Cell<Option<Cmd>>,
    pressed: Cell<Option<Cmd>>,
    live_resize: Cell<bool>,
    resize_cover: HWND,
    hidden_caret: Cell<HWND>,
    drag: Cell<Option<tabs::Drag>>,
    tab_target: Cell<Option<TabTarget>>,
    pub focus: Cell<Option<Cmd>>,
}

impl Frame {
    pub fn new(cfg: Settings, offset: usize, mode: Mode) -> io::Result<Rc<Self>> {
        unsafe {
            let scale = Scale(GetDpiForSystem() as i32);
            let mut area = RECT::default();
            SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut area as *mut RECT).cast(), 0);
            let (width, height) = match mode {
                Mode::Light => (cfg.width, cfg.height),
                Mode::Pro => (cfg.pro_width, cfg.pro_height),
            };
            let w = scale
                .px(width)
                .min(area.right - area.left - scale.px(28))
                .max(scale.px(500));
            let h = scale
                .px(height)
                .min(area.bottom - area.top - scale.px(28))
                .max(scale.px(330));
            let shift = scale.px(28) * (offset % 6) as i32;
            let x = ((area.left + area.right - w) / 2 + shift)
                .min(area.right - w)
                .max(area.left);
            let y = ((area.top + area.bottom - h) / 2 + shift)
                .min(area.bottom - h)
                .max(area.top);
            let instance = GetModuleHandleW(null());
            let hwnd = CreateWindowExW(
                WS_EX_ACCEPTFILES,
                CLASS,
                w!("NoteXX"),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                x,
                y,
                w,
                h,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            if hwnd.is_null() {
                return Err(io::Error::last_os_error());
            }
            shell::taskbar::configure(hwnd, mode);
            let scale = Scale(GetDpiForWindow(hwnd) as i32);
            let fonts = Fonts::new(scale);
            let field = |cue: &str| {
                let child = CreateWindowExW(
                    0,
                    w!("EDIT"),
                    null(),
                    WS_CHILD | WS_CLIPSIBLINGS | WS_TABSTOP | ES_AUTOHSCROLL as u32,
                    0,
                    0,
                    80,
                    24,
                    hwnd,
                    null_mut(),
                    instance,
                    null(),
                );
                SendMessageW(child, WM_SETFONT, fonts.text as usize, 0);
                SendMessageW(child, EM_SETCUEBANNER, 1, wide(cue).as_ptr() as isize);
                SendMessageW(child, EM_SETLIMITTEXT, 8192, 0);
                child
            };
            let overlay = CreateWindowExW(
                0,
                w!("STATIC"),
                null(),
                WS_CHILD | WS_CLIPSIBLINGS,
                0,
                0,
                0,
                0,
                hwnd,
                null_mut(),
                instance,
                null(),
            );
            let query = field("찾을 내용");
            let replacement = field("바꿀 내용");
            if overlay.is_null() || query.is_null() || replacement.is_null() {
                let error = io::Error::last_os_error();
                DestroyWindow(hwnd);
                return Err(error);
            }
            let sidebar = if mode == Mode::Pro {
                let bar = match Sidebar::create(
                    hwnd,
                    field("제목 및 본문 검색"),
                    field("제목 없음"),
                    field("노트북 이름"),
                ) {
                    Ok(bar) => bar,
                    Err(e) => {
                        DestroyWindow(hwnd);
                        return Err(e);
                    }
                };
                bar.resize(&fonts, scale);
                Some(bar)
            } else {
                None
            };
            let tips = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                TOOLTIPS_CLASSW,
                null(),
                WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                hwnd,
                null_mut(),
                instance,
                null(),
            );
            if !tips.is_null() {
                SendMessageW(tips, TTM_SETDELAYTIME, TTDT_INITIAL as usize, 520);
                SendMessageW(tips, TTM_SETMAXTIPWIDTH, 0, scale.px(650) as isize);
            }
            let view = cfg.view(mode);
            let dark = view.theme.dark();
            let frame = Rc::new(Self {
                hwnd,
                screen: RefCell::new(Display {
                    settings: cfg,
                    pro: sidebar.as_ref().map(|_| Default::default()),
                    dark,
                    view_target: Some(mode),
                    applied_accent: Some(crate::accent::resolve(
                        view.accent,
                        view.custom_color,
                        dark,
                    )),
                    split: 500,
                    ..Default::default()
                }),
                scale: Cell::new(scale),
                layout: RefCell::default(),
                fonts: RefCell::new(fonts),
                editor: Cell::new(null_mut()),
                editor_host: Cell::new(null_mut()),
                composing: Cell::new(null_mut()),
                note_save: Default::default(),
                preview: Cell::new(null_mut()),
                wheel: Cell::new(0),
                pending_paint: Default::default(),
                columns: RefCell::default(),
                pictures: RefCell::default(),
                image_drag: RefCell::default(),
                overlay,
                query,
                replacement,
                sidebar,
                tips,
                tools: RefCell::default(),
                hover: Cell::new(None),
                pressed: Cell::new(None),
                live_resize: Cell::new(false),
                resize_cover: resize::create_cover(hwnd),
                hidden_caret: Cell::new(null_mut()),
                drag: Cell::new(None),
                tab_target: Cell::new(None),
                focus: Cell::new(None),
            });
            FRAMES.with(|map| map.borrow_mut().insert(hwnd, frame.clone()));
            SetWindowSubclass(overlay, Some(overlay_proc), 1, hwnd as usize);
            for h in [query, replacement] {
                SetWindowSubclass(h, Some(field_proc), 1, hwnd as usize);
            }
            frame.theme();
            SetWindowPos(
                hwnd,
                null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE,
            );
            frame.reflow();
            Ok(frame)
        }
    }
    pub fn theme(&self) {
        let dark = self.screen.borrow().dark;
        unsafe {
            let set = |attr: i32, value: i32| {
                DwmSetWindowAttribute(self.hwnd, attr as u32, (&value as *const i32).cast(), 4);
            };
            set(DWMWA_USE_IMMERSIVE_DARK_MODE, dark as i32);
            set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
            let theme = if dark {
                w!("DarkMode_Explorer")
            } else {
                w!("Explorer")
            };
            for h in [self.query, self.replacement, self.tips].into_iter().chain(
                self.sidebar
                    .iter()
                    .flat_map(|s| [s.books, s.notes, s.filter, s.title, s.book_name]),
            ) {
                if !h.is_null() {
                    SetWindowTheme(h, theme, null());
                    InvalidateRect(h, null(), 1);
                }
            }
        }
        self.invalidate();
    }
    pub fn show(&self) {
        unsafe {
            if IsIconic(self.hwnd) != 0 {
                ShowWindow(self.hwnd, SW_RESTORE);
            } else if IsWindowVisible(self.hwnd) == 0 {
                ShowWindow(self.hwnd, SW_SHOW);
            }
            SetForegroundWindow(self.hwnd);
            self.focus_body();
            UpdateWindow(self.hwnd);
        }
    }
    pub fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd) != 0 }
    }
    pub fn focus_body(&self) {
        self.focus.set(None);
        let dest = {
            let d = self.screen.borrow();
            if d.panel || !d.has_document() {
                self.hwnd
            } else if d.view == View::Preview {
                self.preview.get()
            } else {
                self.editor.get()
            }
        };
        if !dest.is_null() {
            unsafe {
                SetFocus(dest);
            }
        }
    }
    pub fn animate_switch(&self, cmd: Cmd, old: bool) {
        let mut d = self.screen.borrow_mut();
        if !d.panel || !d.page.rows().contains(&cmd) || d.switch(cmd) == Some(old) {
            return;
        }
        let mut enabled = 0i32;
        unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&mut enabled as *mut i32).cast(),
                0,
            );
            if enabled == 0 || SetTimer(self.hwnd, SWITCH_TIMER, 15, None) == 0 {
                d.motion = None;
                return;
            }
        }
        let from = d
            .motion
            .filter(|m| m.cmd == cmd)
            .map_or(u8::from(old) as f32, |m| m.position(old));
        d.motion = Some(crate::layout::SwitchMotion {
            cmd,
            start: std::time::Instant::now(),
            from,
        });
    }
    pub fn invalidate(&self) {
        unsafe {
            InvalidateRect(self.hwnd, null(), 0);
            InvalidateRect(self.overlay, null(), 0);
        }
    }
    fn invalidate_rect(&self, r: Rect) {
        unsafe {
            InvalidateRect(self.hwnd, &r.raw(), 0);
            if self.layout.borrow().overlay.hit(r.mid_x(), r.mid_y()) {
                InvalidateRect(self.overlay, null(), 0);
            }
        }
    }
    pub fn status(&self) {
        self.invalidate_rect(self.layout.borrow().status);
    }
    pub fn zoom_editor(&self, ed: Edit, percent: i32) {
        // Keep the previous frame visible until the next WM_PAINT. Multiple
        // wheel events can share that paint, independently in each pane.
        let preview = ed.0 == self.preview.get();
        self.pending_paint[preview as usize].set(ed.0);
        ed.zoom(percent);
        unsafe {
            InvalidateRect(ed.0, null(), 0);
        }
    }
    pub fn titlebar(&self) {
        self.invalidate_rect(self.layout.borrow().title);
    }
    pub fn notice(&self, text: impl Into<String>) {
        self.screen.borrow_mut().notice = text.into();
        self.status();
        unsafe {
            SetTimer(self.hwnd, NOTICE_TIMER, 2300, None);
        }
    }
    pub fn note_changed(&self, dirty: bool) {
        self.status();
        unsafe {
            if dirty {
                SetTimer(self.hwnd, NOTE_TIMER, self.note_save.delay_ms(850), None);
            } else {
                KillTimer(self.hwnd, NOTE_TIMER);
            }
        }
    }
    pub fn is_field(&self, child: HWND) -> bool {
        child == self.query
            || child == self.replacement
            || self
                .sidebar
                .as_ref()
                .is_some_and(|s| child == s.filter || child == s.title || child == s.book_name)
    }
    fn is_title(&self, child: HWND) -> bool {
        self.sidebar.as_ref().is_some_and(|s| s.title == child)
    }
    fn field_background(&self, child: HWND, palette: Palette) -> u32 {
        if self.is_title(child) {
            palette.paper
        } else {
            palette.field
        }
    }
    pub fn preview_later(&self) {
        unsafe {
            SetTimer(self.hwnd, PREVIEW_TIMER, 140, None);
        }
    }
    pub fn cancel_preview(&self) {
        unsafe {
            KillTimer(self.hwnd, PREVIEW_TIMER);
        }
    }
    unsafe fn column_input(&self, ed: Edit, msg: u32, wp: usize, lp: isize) -> Option<isize> {
        if self.sidebar.is_none() || self.editor.get() != ed.0 {
            return None;
        }
        // Rich Edit sends synchronous notifications while updating the primary
        // selection. Only the outer message owns the rows.
        let mut columns = self.columns.try_borrow_mut().ok()?;
        if columns.should_finish_ime(msg, wp) {
            drop(columns);
            ed.finish_column_ime(true);
            columns = self.columns.try_borrow_mut().ok()?;
        }
        let before = columns.count();
        if before > 0 {
            match msg {
                WM_PAINT if wp == 0 => {
                    let (dark, font) = self
                        .screen
                        .try_borrow()
                        .map(|d| (d.dark, d.current_view().font))
                        .unwrap_or_default();
                    columns.paint(ed, dark, font);
                    return Some(0);
                }
                WM_ERASEBKGND => return Some(1),
                WM_UNDO | EM_UNDO | edit::EM_REDO => {
                    return Some(columns.history_command(ed, msg, wp, lp));
                }
                WM_IME_SETCONTEXT => {
                    // We draw the composition inline. Leave candidate UI to the IME.
                    use windows_sys::Win32::UI::Input::Ime::ISC_SHOWUICOMPOSITIONWINDOW;
                    drop(columns);
                    return Some(DefSubclassProc(
                        ed.0,
                        msg,
                        wp,
                        lp & !(ISC_SHOWUICOMPOSITIONWINDOW as isize),
                    ));
                }
                _ => (),
            }
        }
        let handled = columns.message(ed, msg, wp, lp);
        if before != columns.count() {
            queue(self.hwnd, Event::Cursor);
        }
        if !handled? {
            self.notice("세로 선택 영역을 편집할 수 없습니다.");
        }
        Some(0)
    }

    pub fn set_preview(&self, ed: Edit) {
        self.preview.set(ed.0);
        unsafe {
            SetWindowSubclass(ed.0, Some(editor_proc), 2, self.hwnd as usize);
        }
    }
    pub fn set_editor(&self, editor: Edit, host: HWND) {
        let previous = self.editor.replace(editor.0);
        let old_host = self.editor_host.replace(host);
        if previous != editor.0 {
            // A Pro note replaces the source HWND and reuses the preview.
            // Buffer their first paint before reflow exposes the new note.
            if self.sidebar.is_some() {
                self.pending_paint[0].set(editor.0);
                self.pending_paint[1].set(self.preview.get());
            }
            self.cancel_image_drag();
            self.pictures.replace(Default::default());
            self.columns.borrow_mut().clear(Edit(previous));
            unsafe {
                SetWindowSubclass(editor.0, Some(editor_proc), 1, self.hwnd as usize);
            }
        }
        if old_host != host && !old_host.is_null() {
            unsafe {
                ShowWindow(old_host, SW_HIDE);
            }
        }
    }

    pub fn reflow(&self) {
        self.arrange(Arrange::Full)
    }
    pub fn arrange_search(&self) {
        self.arrange(Arrange::Search)
    }
    fn arrange(&self, mode: Arrange) {
        unsafe {
            if IsIconic(self.hwnd) != 0 {
                return;
            }
            let mut rc = RECT::default();
            GetClientRect(self.hwnd, &mut rc);
            if rc.right == 0 || rc.bottom == 0 {
                return;
            }
            let s = self.scale.get();
            let layout = Layout::build(rc.right, rc.bottom, s, &self.screen.borrow());
            let resizing = mode == Arrange::Resize;
            let live = self.live_resize.get() && !self.resize_cover.is_null() && self.visible();
            let mut moves = Vec::with_capacity(10);
            let mut place = |h: HWND, r: Rect, old: Rect, rich: bool| {
                if h.is_null() || (resizing && r == old) {
                    return;
                }
                let host = if h == self.editor.get() {
                    self.editor_host.get()
                } else {
                    h
                };
                if r.w <= 0 || r.h <= 0 {
                    if live {
                        moves.push((
                            host,
                            r,
                            SWP_HIDEWINDOW
                                | SWP_NOMOVE
                                | SWP_NOSIZE
                                | SWP_NOZORDER
                                | SWP_NOACTIVATE
                                | SWP_NOREDRAW,
                        ));
                    } else {
                        ShowWindow(host, SW_HIDE);
                    }
                    return;
                }
                // Rich Edit scales the formatting rectangle with EM_SETZOOM.
                // Keep the page padding outside that coordinate system.
                let r = if rich {
                    let margin = if r.w < s.px(200) {
                        s.px(8)
                    } else if r.w < s.px(450) {
                        s.px(17)
                    } else {
                        s.px(27)
                    };
                    Rect::new(
                        r.x + margin,
                        r.y + s.px(20),
                        (r.w - 2 * margin).max(1),
                        (r.h - s.px(29)).max(1),
                    )
                } else {
                    r
                };
                let mut flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
                if live {
                    flags |= SWP_NOREDRAW;
                } else if resizing {
                    // Keep the last complete frame on screen. Copying old
                    // pixels or erasing children during positioning exposes
                    // partially resized controls before the next WM_PAINT.
                    flags |= SWP_NOCOPYBITS | SWP_DEFERERASE;
                }
                if rich || resizing {
                    flags |= SWP_NOZORDER;
                }
                if h != host {
                    SetWindowPos(h, null_mut(), 0, 0, r.w, r.h, flags);
                }
                moves.push((host, r, flags));
            };
            let previous = self.layout.borrow();
            if mode != Arrange::Search {
                place(self.editor.get(), layout.editor, previous.editor, true);
                place(self.preview.get(), layout.preview, previous.preview, true);
            }
            let field = |r: Rect, left: i32| {
                if r.w <= 0 {
                    return Rect::default();
                }
                let h = s.px(20);
                Rect::new(r.x + s.px(left), r.mid_y() - h / 2, r.w - s.px(left + 8), h)
            };
            if let Some(sbar) = &self.sidebar {
                let panes = &layout.panes;
                // Keep stationary list boxes in place, including their Z order.
                let last = previous.panes.book_list;
                if last != panes.book_list {
                    place(sbar.books, panes.book_list, last, false);
                }
                place(
                    sbar.title,
                    panes.title_field,
                    previous.panes.title_field,
                    false,
                );
                let screen = self.screen.borrow();
                let pro = screen.pro.as_ref().unwrap();
                if !pro.notes.is_empty() {
                    place(sbar.notes, panes.note_list, previous.panes.note_list, false);
                } else if !resizing {
                    ShowWindow(sbar.notes, SW_HIDE);
                }
                let filter = |rect| {
                    let mut r = field(rect, 30);
                    if pro.filtering && r.w > 0 {
                        r.w -= s.px(23);
                    }
                    r
                };
                place(
                    sbar.filter,
                    filter(panes.filter),
                    filter(previous.panes.filter),
                    false,
                );
            }
            let card = layout.overlay;
            place(self.overlay, card, previous.overlay, false);
            place(
                self.query,
                field(layout.find_box, 35),
                field(previous.find_box, 35),
                false,
            );
            place(
                self.replacement,
                field(layout.replace_box, 11),
                field(previous.replace_box, 11),
                false,
            );
            if live {
                moves.push((
                    self.resize_cover,
                    layout.area,
                    SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOREDRAW,
                ));
            }
            place_children(&moves);
            // Once initialized, Rich Edit tracks the client rectangle itself
            // on WM_SIZE, including at non-default zoom levels.
            if mode == Arrange::Full {
                for (h, pane) in [
                    (self.editor.get(), layout.editor),
                    (self.preview.get(), layout.preview),
                ] {
                    if !h.is_null() && pane.w > 0 && pane.h > 0 {
                        let mut client = RECT::default();
                        GetClientRect(h, &mut client);
                        SendMessageW(h, EM_SETRECTNP, 0, (&client as *const RECT) as isize);
                        InvalidateRect(h, null(), 0);
                    }
                }
            }
            let editor = self.editor.get();
            if !editor.is_null() && layout.editor.w > 0 && self.screen.borrow().current_view().wrap
            {
                Edit(editor).hide_horizontal_bar();
            }
            if let Some(sbar) = &self.sidebar {
                if !live && previous.panes.book_list.w != layout.panes.book_list.w {
                    InvalidateRect(sbar.books, null(), 0);
                }
                if !live && previous.panes.note_list.w != layout.panes.note_list.w {
                    InvalidateRect(sbar.notes, null(), 0);
                }
                if layout.panes.books.w == 0 && sbar.contains(GetFocus()) {
                    self.focus_body();
                }
                let above = if live { self.resize_cover } else { HWND_TOP };
                sbar.position_rename(&layout, &self.screen.borrow(), above);
            }
            if card.w > 0
                && (!resizing || card.w != previous.overlay.w || card.h != previous.overlay.h)
            {
                let region = CreateRoundRectRgn(0, 0, card.w + 1, card.h + 1, s.px(20), s.px(20));
                if !region.is_null() && SetWindowRgn(self.overlay, region, i32::from(!live)) == 0 {
                    DeleteObject(region);
                }
            }

            if !live && (!resizing || previous.buttons != layout.buttons) {
                self.refresh_tools(&layout);
            }
            drop(previous);
            self.layout.replace(layout);
            if live {
                if !self.present_resize() {
                    self.restore_children();
                }
            } else {
                self.invalidate();
            }
        }
    }

    unsafe fn set_live_resize(&self, active: bool) {
        if self.live_resize.replace(active) == active {
            return;
        }
        let style = GetWindowLongW(self.hwnd, GWL_EXSTYLE) as u32;
        if active {
            let focus = GetFocus();
            if IsChild(self.hwnd, focus) != 0 && HideCaret(focus) != 0 {
                self.hidden_caret.set(focus);
            }
            KillTimer(self.hwnd, RESIZE_TIMER);
            SendMessageW(self.tips, TTM_ACTIVATE, 0, 0);
            // The cover already buffers the full frame. WS_EX_COMPOSITED
            // can clip it to the old window bounds during growth, so only
            // use the extra buffering for fixed-size divider drags.
            if self.pressed.get().is_some_and(Cmd::divider) {
                SetWindowLongW(self.hwnd, GWL_EXSTYLE, (style | WS_EX_COMPOSITED) as i32);
            }
        } else {
            self.hide_resize_cover();
            if style & WS_EX_COMPOSITED != 0 {
                SetWindowLongW(self.hwnd, GWL_EXSTYLE, (style & !WS_EX_COMPOSITED) as i32);
            }
            let caret = self.hidden_caret.replace(null_mut());
            if !caret.is_null() && GetFocus() == caret {
                ShowCaret(caret);
            }
            self.refresh_tools(&self.layout.borrow());
            SendMessageW(self.tips, TTM_ACTIVATE, 1, 0);
            queue(self.hwnd, Event::Resized);
        }
    }

    fn refresh_tools(&self, layout: &Layout) {
        if self.tips.is_null() {
            return;
        }
        let mut tools = self.tools.borrow_mut();
        for (_, tool) in tools.drain(..) {
            unsafe {
                SendMessageW(
                    self.tips,
                    TTM_DELTOOLW,
                    0,
                    (&tool as *const TTTOOLINFOW) as isize,
                );
            }
        }
        let d = self.screen.borrow();
        for &(cmd, r) in layout.buttons.iter().rev() {
            let hint = match cmd {
                Cmd::Tab(i) => d.tabs[i].hint.as_str(),
                Cmd::NewWindow if d.pro.is_some() => "새 Light 창 (Ctrl+Shift+O)",
                Cmd::NewWindow => "새 Light 창 (Ctrl+N)",
                Cmd::Open => "열기 (Ctrl+O)",
                Cmd::Save => "저장 (Ctrl+S)",
                _ => cmd.hint(),
            };
            if hint.is_empty() {
                continue;
            }
            let mut text = wide(hint);
            let tool = TTTOOLINFOW {
                cbSize: size_of::<TTTOOLINFOW>() as u32,
                hwnd: self.hwnd,
                uFlags: TTF_SUBCLASS,
                uId: 1 + tools.len(),
                rect: r.raw(),
                lpszText: text.as_mut_ptr(),
                ..Default::default()
            };
            unsafe {
                SendMessageW(
                    self.tips,
                    TTM_ADDTOOLW,
                    0,
                    (&tool as *const TTTOOLINFOW) as isize,
                );
            }
            tools.push((text, tool));
        }
    }

    pub fn menu_point(&self, cmd: Cmd) -> POINT {
        let layout = self.layout.borrow();
        let r = layout
            .button(cmd)
            .or_else(|| match cmd {
                Cmd::Show(Menu::Move | Menu::Note) => Some(layout.panes.title_field),
                Cmd::Show(Menu::BookIcon) => layout
                    .button(Cmd::Show(Menu::Book))
                    .or_else(|| layout.button(Cmd::Show(Menu::Books))),
                Cmd::Show(Menu::Book) => layout.button(Cmd::Show(Menu::Books)),
                Cmd::Show(Menu::Books) => layout.button(Cmd::Show(Menu::Book)),
                Cmd::Show(Menu::Notes) => Some(layout.panes.filter),
                _ => None,
            })
            .unwrap_or(layout.toolbar);
        let y = if r.y >= layout.status.y {
            r.y
        } else {
            r.bottom()
        };
        let mut p = POINT { x: r.x, y };
        unsafe {
            ClientToScreen(self.hwnd, &mut p);
        }
        p
    }
    pub fn navigate(&self, back: bool) {
        let l = self.layout.borrow();
        let panel = self.screen.borrow().panel;
        let available: Vec<Cmd> = l
            .buttons
            .iter()
            .map(|b| b.0)
            .filter(|cmd| {
                if panel {
                    matches!(
                        cmd,
                        Cmd::ViewTarget(_)
                            | Cmd::Theme(_)
                            | Cmd::Accent(_)
                            | Cmd::Wrap
                            | Cmd::DateFormat
                            | Cmd::Background
                            | Cmd::Automatic
                            | Cmd::CheckUpdate
                            | Cmd::ToggleExtension(_)
                            | Cmd::FileAssociations
                            | Cmd::Alias
                            | Cmd::NoteXXAlias
                            | Cmd::Back
                            | Cmd::Settings(_)
                            | Cmd::FontReset
                            | Cmd::FontFamily
                            | Cmd::FontStyle
                            | Cmd::FontSize
                            | Cmd::FontStep(_)
                    )
                } else {
                    !matches!(
                        cmd,
                        Cmd::Minimize
                            | Cmd::Maximize
                            | Cmd::CloseWindow
                            | Cmd::CloseTab(_)
                            | Cmd::Tab(_)
                            | Cmd::Divider
                            | Cmd::BooksDivider
                            | Cmd::NotesDivider
                    )
                }
            })
            .collect();
        if available.is_empty() {
            return;
        }
        let n = available.len();
        let idx = self
            .focus
            .get()
            .and_then(|c| available.iter().position(|cmd| *cmd == c))
            .map(|old| {
                if back {
                    (old + n - 1) % n
                } else {
                    (old + 1) % n
                }
            })
            .unwrap_or(if back { n - 1 } else { 0 });
        self.focus.set(Some(available[idx]));
        unsafe {
            SetFocus(self.hwnd);
        }
        self.invalidate();
    }
    pub fn update_hover(&self, hit: Option<Cmd>) {
        let old = self.hover.replace(hit);
        if hit == old {
            return;
        }
        let layout = self.layout.borrow();
        for c in [old, hit].into_iter().flatten() {
            if let Some(r) = layout.button(c) {
                self.invalidate_rect(r);
            }
        }
    }
    fn render(&self, target: HWND) {
        self.with_paint_state(|ui| {
            let overlay = target == self.overlay;
            let border = if overlay || ui.maximized {
                0
            } else {
                self.border_width()
            };
            paint::paint(target, ui, overlay, border);
        });
    }
    fn work_area(&self) -> Option<RECT> {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let monitor = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
        (unsafe { GetMonitorInfoW(monitor, &mut info) } != 0).then_some(info.rcWork)
    }
    fn border_width(&self) -> i32 {
        unsafe {
            let arranged = IsWindowArranged(self.hwnd) != 0;
            if self.sidebar.is_none() {
                return i32::from(arranged);
            }
            if arranged {
                return PRO_BORDER;
            }
            // Manual tiling and some snap transitions don't set IsWindowArranged.
            let Some(work) = self.work_area() else {
                return 0;
            };
            let mut r = RECT::default();
            if GetWindowRect(self.hwnd, &mut r) != 0
                && (r.left == work.left
                    || r.top == work.top
                    || r.right == work.right
                    || r.bottom == work.bottom)
            {
                return PRO_BORDER;
            }
            0
        }
    }
    fn with_paint_state(&self, draw: impl FnOnce(&PaintState<'_>)) {
        let screen = self.screen.borrow();
        let layout = self.layout.borrow();
        let fonts = self.fonts.borrow();
        let ui = PaintState {
            display: &screen,
            layout: &layout,
            fonts: &fonts,
            hover: self.hover.get(),
            pressed: self.pressed.get(),
            dragging: self.dragging_tab(),
            dragging_note: self.dragging_note(),
            tab_target: self.tab_target.get(),
            focus: self.focus.get(),
            maximized: unsafe { IsZoomed(self.hwnd) != 0 },
            query: self.query,
            replacement: self.replacement,
            filter: self.sidebar.as_ref().map_or(null_mut(), |s| s.filter),
        };
        draw(&ui);
    }
}

unsafe extern "system" fn overlay_proc(
    hwnd: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    id: usize,
    parent: usize,
) -> isize {
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(overlay_proc), id);
    }
    let owner = parent as HWND;
    if let Some(frame) = FRAMES.with(|f| f.borrow().get(&owner).cloned()) {
        match msg {
            WM_NCHITTEST => return HTCLIENT as isize,
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                frame.render(hwnd);
                return 0;
            }
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
                let mut pt = coords(lp);
                MapWindowPoints(hwnd, owner, &mut pt, 1);
                let hit = frame
                    .layout
                    .borrow()
                    .hit(pt.x, pt.y)
                    .filter(|cmd| *cmd != Cmd::Divider);
                if msg == WM_MOUSEMOVE {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        hwndTrack: hwnd,
                        dwFlags: TME_LEAVE,
                        ..Default::default()
                    };
                    TrackMouseEvent(&mut track);
                    frame.update_hover(hit);
                } else if msg == WM_LBUTTONDOWN && hit.is_some() {
                    frame.pressed.set(hit);
                    SetCapture(owner);
                    InvalidateRect(hwnd, null(), 0);
                }
                return 0;
            }
            WM_MOUSELEAVE => {
                frame.update_hover(None);
                return 0;
            }
            _ => (),
        }
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

pub fn has_selection(owner: HWND, ed: Edit) -> bool {
    let r = ed.selection();
    r.start != r.end
        || FRAMES.with(|frames| {
            frames.borrow().get(&owner).is_some_and(|frame| {
                frame.editor.get() == ed.0 && frame.columns.borrow().selected()
            })
        })
}

pub fn toolbar_at(owner: HWND, mut pt: POINT) -> Option<Cmd> {
    let frame = FRAMES.with(|m| m.borrow().get(&owner).cloned())?;
    unsafe {
        ScreenToClient(owner, &mut pt);
    }
    let layout = frame.layout.borrow();
    layout.toolbar_at(pt.x, pt.y)
}
fn coords(lp: isize) -> POINT {
    POINT {
        x: lp as i16 as i32,
        y: (lp >> 16) as i16 as i32,
    }
}

// Shift+F10 and the menu key supply (-1, -1) instead of a screen point.
unsafe fn context_point(child: HWND, lp: isize) -> POINT {
    if lp != -1 {
        return coords(lp);
    }
    let mut pt = POINT::default();
    if GetFocus() == child && GetCaretPos(&mut pt) != 0 {
        pt.y += Scale(GetDpiForWindow(child) as i32).px(18);
        ClientToScreen(child, &mut pt);
    } else {
        GetCursorPos(&mut pt);
    }
    pt
}

// Rich Edit does not emit EN_VSCROLL for every scrollbar thumb drag. Forward
// the end of the control's tracking loop as well as keyboard / wheel events.
unsafe extern "system" fn editor_proc(
    hwnd: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    id: usize,
    parent: usize,
) -> isize {
    if id == 1
        && matches!(
            msg,
            WM_IME_STARTCOMPOSITION | WM_IME_ENDCOMPOSITION | WM_NCDESTROY | WM_KILLFOCUS
        )
    {
        if let Some(frame) = FRAMES.with(|f| f.borrow().get(&(parent as HWND)).cloned()) {
            if msg == WM_IME_STARTCOMPOSITION {
                frame.composing.set(hwnd);
            } else if frame.composing.get() == hwnd {
                frame.composing.set(null_mut());
                if msg != WM_NCDESTROY {
                    queue(parent as HWND, Event::Content(hwnd));
                }
            }
        }
    }
    if matches!(
        msg,
        WM_PRINTCLIENT
            | WM_PAINT
            | WM_ERASEBKGND
            | WM_SETCURSOR
            | WM_LBUTTONDOWN
            | WM_LBUTTONDBLCLK
            | WM_RBUTTONDOWN
            | WM_RBUTTONUP
            | WM_MOUSEMOVE
            | WM_LBUTTONUP
            | WM_CANCELMODE
            | WM_CAPTURECHANGED
    ) {
        if let Some(frame) = FRAMES.with(|f| f.borrow().get(&(parent as HWND)).cloned()) {
            let column_paint = msg == WM_PAINT
                && id == 1
                && frame.columns.try_borrow().is_ok_and(|c| c.count() > 0);
            let pending = &frame.pending_paint[usize::from(id == 2)];
            if pending.get() == hwnd {
                if msg == WM_ERASEBKGND {
                    return 1;
                }
                if msg == WM_PAINT && wp == 0 {
                    // Column painting already buffers the text and its overlay.
                    // Pictures are included by the WM_PRINTCLIENT handler.
                    if !column_paint {
                        Edit(hwnd).paint_buffered(false, |_| {});
                        pending.set(null_mut());
                        return 0;
                    }
                    pending.set(null_mut());
                }
            }
            if !column_paint {
                if let Some(result) = frame.picture_input(Edit(hwnd), msg, wp, lp) {
                    return result;
                }
            }
        }
    }
    if id == 2 && msg == WM_LBUTTONUP {
        queue(parent as HWND, Event::PreviewClick(coords(lp)));
    }
    if id == 1 && msg == WM_PASTE {
        invoke(parent as HWND, Cmd::Paste);
        return 0;
    }
    if id == 1 && (msg < WM_USER || matches!(msg, edit::EM_PASTESPECIAL | edit::EM_REDO)) {
        if let Some(frame) = FRAMES.with(|f| f.borrow().get(&(parent as HWND)).cloned()) {
            if let Some(result) = frame.column_input(Edit(hwnd), msg, wp, lp) {
                return result;
            }
        }
    }
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(editor_proc), id);
    }
    let result = DefSubclassProc(hwnd, msg, wp, lp);
    if (msg == WM_NCLBUTTONDOWN && wp == HTVSCROLL as usize)
        || (msg == WM_VSCROLL && matches!(wp as u16 as i32, SB_THUMBPOSITION | SB_ENDSCROLL))
    {
        queue(parent as HWND, Event::Scroll);
    }
    result
}

// The stock edit cue uses a fixed gray even on a dark background. Keep the
// native cue for assistive technology and correct its contrast when empty.
unsafe extern "system" fn field_proc(
    hwnd: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    id: usize,
    parent: usize,
) -> isize {
    if msg == WM_CONTEXTMENU {
        SetFocus(hwnd);
        queue(
            parent as HWND,
            Event::FieldMenu(hwnd, context_point(hwnd, lp)),
        );
        return 0;
    }
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(field_proc), id);
    }
    let result = DefSubclassProc(hwnd, msg, wp, lp);
    if msg != WM_PAINT || GetWindowTextLengthW(hwnd) != 0 {
        return result;
    }
    let Some(frame) = FRAMES.with(|frames| frames.borrow().get(&(parent as HWND)).cloned()) else {
        return result;
    };
    if !frame.screen.borrow().dark {
        return result;
    }
    let focus = GetFocus() == hwnd;
    if focus {
        HideCaret(hwnd);
    }
    let dc = GetDC(hwnd);
    draw_field_cue(&frame, hwnd, dc);
    ReleaseDC(hwnd, dc);
    if focus {
        ShowCaret(hwnd);
    }
    result
}

unsafe fn draw_field_cue(frame: &Frame, hwnd: HWND, dc: HDC) {
    let palette = Palette::new(true);
    let saved = SaveDC(dc);
    let mut r = RECT::default();
    GetClientRect(hwnd, &mut r);
    SetDCBrushColor(dc, frame.field_background(hwnd, palette));
    FillRect(dc, &r, GetStockObject(DC_BRUSH));
    r.left += frame.scale.get().px(2);
    SelectObject(dc, SendMessageW(hwnd, WM_GETFONT, 0, 0) as HFONT);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, palette.dim);
    let placeholder;
    let cue = if frame.is_title(hwnd) {
        placeholder = wide(
            frame
                .screen
                .borrow()
                .pro
                .as_ref()
                .and_then(|v| v.note.as_deref())
                .unwrap_or("제목 없음"),
        );
        placeholder.as_ptr()
    } else if frame.sidebar.as_ref().is_some_and(|s| s.book_name == hwnd) {
        w!("노트북 이름")
    } else if frame.sidebar.as_ref().is_some_and(|s| s.filter == hwnd) {
        w!("제목 및 본문 검색")
    } else if hwnd == frame.query {
        w!("찾을 내용")
    } else {
        w!("바꿀 내용")
    };
    DrawTextW(
        dc,
        cue,
        -1,
        &mut r,
        DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
    );
    RestoreDC(dc, saved);
}

unsafe fn hit_test(frame: &Frame, lp: isize) -> isize {
    let mut pt = coords(lp);
    ScreenToClient(frame.hwnd, &mut pt);
    let l = frame.layout.borrow();
    let (x, y) = (pt.x, pt.y);
    if IsZoomed(frame.hwnd) == 0 {
        let pad = frame.scale.get().px(6);
        let (left, right, top, bottom) =
            (x < pad, x >= l.area.w - pad, y < pad, y >= l.area.h - pad);
        let edge = match (left, right, top, bottom) {
            (true, _, true, _) => HTTOPLEFT,
            (_, true, true, _) => HTTOPRIGHT,
            (true, _, _, true) => HTBOTTOMLEFT,
            (_, true, _, true) => HTBOTTOMRIGHT,
            (_, _, true, _) => HTTOP,
            (_, _, _, true) => HTBOTTOM,
            (true, _, _, _) => HTLEFT,
            (_, true, _, _) => HTRIGHT,
            _ => HTNOWHERE,
        };
        if edge != HTNOWHERE {
            return edge as isize;
        }
    }
    if l.title.hit(x, y) {
        return match l.hit(x, y) {
            Some(Cmd::Maximize) => HTMAXBUTTON as isize,
            Some(_) => HTCLIENT as isize,
            None => HTCAPTION as isize,
        };
    }
    HTCLIENT as isize
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        WM_NCCALCSIZE if wp != 0 => {
            if IsZoomed(hwnd) != 0 {
                let client = &mut (*(lp as *mut NCCALCSIZE_PARAMS)).rgrc[0];
                let dpi = GetDpiForWindow(hwnd);
                let border = GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi)
                    + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                client.left += border;
                client.top += border;
                client.bottom -= border;
                client.right -= border;
            }
            return 0;
        }
        WM_GETMINMAXINFO => {
            let scale = Scale(GetDpiForWindow(hwnd).max(96) as i32);
            let info = &mut *(lp as *mut MINMAXINFO);
            info.ptMinTrackSize = POINT {
                x: scale.px(500),
                y: scale.px(330),
            };
            return 0;
        }
        WM_NCACTIVATE => return DefWindowProcW(hwnd, msg, wp, -1),
        WM_ERASEBKGND => return 1,
        WM_DESTROY => shell::taskbar::clear(hwnd),
        WM_NCDESTROY => {
            FRAMES.with(|frames| frames.borrow_mut().remove(&hwnd));
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        _ => (),
    }
    let Some(frame) = FRAMES.with(|frames| frames.borrow().get(&hwnd).cloned()) else {
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    match msg {
        WM_NCHITTEST => return hit_test(&frame, lp),
        WM_PAINT => frame.render(hwnd),
        WM_CLOSE => invoke(hwnd, Cmd::CloseWindow),
        WM_DROPFILES => queue(hwnd, Event::Files(shell::dropped_files(wp as _))),
        WM_MOVE => frame.invalidate(),
        WM_SIZING | WM_EXITSIZEMOVE => {
            // WM_ENTERSIZEMOVE also fires for a move with no size change.
            frame.set_live_resize(msg == WM_SIZING);
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_SIZE if wp != SIZE_MINIMIZED as usize => {
            frame.arrange(Arrange::Resize);
            if !frame.live_resize.get() {
                SetTimer(hwnd, RESIZE_TIMER, 160, None);
            }
        }
        WM_DPICHANGED => {
            let s = Scale((wp & 0xffff) as i32);
            frame.scale.set(s);
            let fonts = Fonts::new(s);
            for field in [frame.query, frame.replacement] {
                SendMessageW(field, WM_SETFONT, fonts.text as usize, 1);
            }
            if let Some(s) = &frame.sidebar {
                s.resize(&fonts, frame.scale.get());
            }
            frame.fonts.replace(fonts);
            let r = *(lp as *const RECT);
            SetWindowPos(
                hwnd,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            frame.reflow();
            SetTimer(hwnd, RESIZE_TIMER, 180, None);
        }
        WM_ACTIVATE if wp & 0xffff != WA_INACTIVE as usize => {
            queue(hwnd, Event::Activated);
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_SETFOCUS => {
            if frame.focus.get().is_none() && !frame.screen.borrow().panel {
                frame.focus_body();
            }
        }
        WM_COMMAND if lp != 0 => {
            let child = lp as HWND;
            let command = (wp >> 16) as u32;
            if let Some(s) = frame.sidebar.as_ref().filter(|s| s.is_list(child)) {
                match command {
                    LBN_SELCHANGE => {
                        let i = SendMessageW(child, LB_GETCURSEL, 0, 0);
                        if i >= 0 {
                            invoke(hwnd, Cmd::Library(s.select_cmd(child, i as usize)));
                        }
                    }
                    LBN_DBLCLK => frame.focus_body(),
                    LBN_SETFOCUS => frame.focus.set(None),
                    _ => (),
                }
            } else if frame.is_field(child) {
                if command == EN_KILLFOCUS {
                    if let Some(s) = frame.sidebar.as_ref().filter(|s| s.book_name == child) {
                        s.hide_rename();
                    }
                }
                if command == EN_KILLFOCUS && frame.is_title(child) {
                    queue(hwnd, Event::CommitTitle);
                }
                if command == EN_CHANGE && frame.sidebar.as_ref().is_some_and(|s| s.filter == child)
                {
                    queue(hwnd, Event::FilterChanged);
                }
                if command == EN_CHANGE && child == frame.query {
                    queue(hwnd, Event::FieldChanged);
                }
                if command == EN_SETFOCUS || command == EN_KILLFOCUS {
                    frame.invalidate();
                }
            } else if child != frame.preview.get() {
                match command {
                    EN_CHANGE => {
                        if child == frame.editor.get() {
                            if let Ok(mut columns) = frame.columns.try_borrow_mut() {
                                columns.clear(Edit(child));
                            }
                        }
                        queue(hwnd, Event::Content(child))
                    }
                    EN_MAXTEXT => {
                        frame.notice("문서 크기 한도에 도달했습니다. 입력한 내용을 확인해 주세요.")
                    }
                    EN_VSCROLL if child == frame.editor.get() => queue(hwnd, Event::Scroll),
                    EN_SETFOCUS => {
                        frame.focus.set(None);
                        frame.status();
                    }
                    _ => (),
                }
            }
        }
        WM_NOTIFY if lp != 0 => {
            let hdr = &*(lp as *const NMHDR);
            if hdr.code == edit::EN_SELCHANGE && hdr.hwndFrom == frame.editor.get() {
                if let Ok(mut columns) = frame.columns.try_borrow_mut() {
                    columns.clear(Edit(hdr.hwndFrom));
                }
                queue(hwnd, Event::Cursor);
            }
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_DRAWITEM if lp != 0 => {
            let item = &*(lp as *const DRAWITEMSTRUCT);
            if item.CtlType == ODT_STATIC {
                // Layered backdrop for the modal content card.
                FillRect(item.hDC, &item.rcItem, GetStockObject(BLACK_BRUSH));
                return 1;
            }
            if let Some(s) = frame.sidebar.as_ref().filter(|s| s.is_list(item.hwndItem)) {
                frame.with_paint_state(|ui| paint::draw_row(item, ui, item.hwndItem == s.books));
                return 1;
            }
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_CTLCOLORLISTBOX if frame.sidebar.is_some() => {
            let colors = Palette::for_display(&frame.screen.borrow());
            let background = if frame
                .sidebar
                .as_ref()
                .is_some_and(|s| s.books == lp as HWND)
            {
                colors.base
            } else {
                colors.paper
            };
            SetBkColor(wp as HDC, background);
            SetDCBrushColor(wp as HDC, background);
            return GetStockObject(DC_BRUSH) as isize;
        }
        WM_CTLCOLOREDIT if frame.is_field(lp as HWND) => {
            let palette = Palette::for_display(&frame.screen.borrow());
            let dc = wp as HDC;
            SetTextColor(dc, palette.ink);
            let background = frame.field_background(lp as HWND, palette);
            SetBkColor(dc, background);
            SetDCBrushColor(dc, background);
            return GetStockObject(DC_BRUSH) as isize;
        }
        WM_TIMER => match wp {
            DRAG_SCROLL_TIMER => frame.scroll_drag(),
            SWITCH_TIMER => {
                let mut d = frame.screen.borrow_mut();
                let rect = d.motion.and_then(|m| frame.layout.borrow().button(m.cmd));
                if !d.panel || rect.is_none() || d.motion.is_none_or(|m| m.progress() >= 1.0) {
                    KillTimer(hwnd, wp);
                    d.motion = None;
                }
                if let Some(r) = rect {
                    frame.invalidate_rect(r);
                }
            }
            904 => {
                KillTimer(hwnd, 904);
                queue(hwnd, Event::SaveZoom);
            }
            NOTE_TIMER => {
                KillTimer(hwnd, wp);
                queue(hwnd, Event::SaveNote);
            }
            PREVIEW_TIMER => {
                KillTimer(hwnd, wp);
                queue(hwnd, Event::RefreshPreview);
            }
            NOTICE_TIMER => {
                KillTimer(hwnd, wp);
                frame.screen.borrow_mut().notice.clear();
                frame.status();
            }
            RESIZE_TIMER => {
                KillTimer(hwnd, wp);
                queue(hwnd, Event::Resized);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        },
        WM_MOUSEMOVE | WM_NCMOUSEMOVE => {
            let nonclient = msg == WM_NCMOUSEMOVE;
            let mut pt = coords(lp);
            if nonclient {
                ScreenToClient(hwnd, &mut pt);
            }
            if frame.track_drag(pt, false) {
                return 0;
            }
            if let Some(cmd @ (Cmd::BooksDivider | Cmd::NotesDivider)) = frame
                .pressed
                .get()
                .filter(|_| frame.layout.borrow().panes.books.w > 0)
            {
                let l = frame.layout.borrow();
                let scale = frame.scale.get();
                let first = cmd == Cmd::BooksDivider;
                let vertical_drag = first && l.panes.notes.x == 0;
                let position = if vertical_drag {
                    pt.y - l.panes.books.y
                } else {
                    pt.x
                };
                let changed = {
                    let mut screen = frame.screen.borrow_mut();
                    let nav = &mut screen.pro.as_mut().unwrap().navigation;
                    let old = *nav;
                    nav.drag(
                        scale.dip(l.area.w),
                        scale.dip(l.panes.notes.bottom() - l.panes.books.y),
                        first,
                        scale.dip(position.max(0)),
                    );
                    old != *nav
                };
                drop(l);
                if changed {
                    frame.arrange(Arrange::Resize);
                }
                SetCursor(LoadCursorW(
                    null_mut(),
                    if vertical_drag {
                        IDC_SIZENS
                    } else {
                        IDC_SIZEWE
                    },
                ));
            } else if frame.pressed.get() == Some(Cmd::Divider) {
                let body = frame.layout.borrow().body;
                let split = ((pt.x - body.x) * 1000 / body.w.max(1)).clamp(250, 750);
                if frame.screen.borrow().split != split {
                    frame.screen.borrow_mut().split = split;
                    frame.arrange(Arrange::Resize);
                }
                SetCursor(LoadCursorW(null_mut(), IDC_SIZEWE));
            } else {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    hwndTrack: hwnd,
                    dwFlags: TME_LEAVE | if nonclient { TME_NONCLIENT } else { 0 },
                    ..Default::default()
                };
                TrackMouseEvent(&mut track);
                let hit = frame.layout.borrow().hit(pt.x, pt.y);
                frame.update_hover(hit);
            }
            if nonclient {
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
        }
        WM_MOUSELEAVE | WM_NCMOUSELEAVE => frame.update_hover(None),
        WM_SETCURSOR
            if lp as u16 as u32 == HTCLIENT && frame.hover.get().is_some_and(Cmd::divider) =>
        {
            let vertical_drag = frame.hover.get() == Some(Cmd::BooksDivider)
                && frame.layout.borrow().panes.notes.x == 0;
            SetCursor(LoadCursorW(
                null_mut(),
                if vertical_drag {
                    IDC_SIZENS
                } else {
                    IDC_SIZEWE
                },
            ));
            return 1;
        }
        WM_LBUTTONDOWN | WM_NCLBUTTONDOWN
            if msg == WM_LBUTTONDOWN || wp == HTMAXBUTTON as usize =>
        {
            if let Some(s) = &frame.sidebar {
                s.cancel_rename();
            }
            let mut pt = coords(lp);
            if msg == WM_NCLBUTTONDOWN {
                ScreenToClient(hwnd, &mut pt);
            }
            let hit = frame.layout.borrow().hit(pt.x, pt.y);
            frame.pressed.set(hit);
            frame.focus.set(None);
            if hit.is_some() {
                SetCapture(hwnd);
            }
            if hit.is_some_and(Cmd::divider) {
                if GetCapture() != hwnd {
                    frame.pressed.set(None);
                    return 0;
                }
                frame.set_live_resize(true);
            }
            if let Some(Cmd::Tab(index)) = hit {
                frame.start_tab_drag(index, pt);
            }
            frame.invalidate_rect(
                frame
                    .layout
                    .borrow()
                    .button(hit.unwrap_or(Cmd::Back))
                    .unwrap_or_default(),
            );
        }
        WM_LBUTTONUP | WM_NCLBUTTONUP if msg == WM_LBUTTONUP || wp == HTMAXBUTTON as usize => {
            let mut pt = coords(lp);
            if msg == WM_NCLBUTTONUP {
                ScreenToClient(hwnd, &mut pt);
            }
            let dragged = frame.track_drag(pt, false);
            frame.end_drag(true);
            let hit = frame.layout.borrow().hit(pt.x, pt.y);
            let old = frame.pressed.take();
            if old.is_some_and(Cmd::divider) {
                frame.set_live_resize(false);
                frame.update_hover(hit);
            }
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            if let Some(cmd) = old.filter(|c| !dragged && Some(*c) == hit && !c.divider()) {
                invoke(hwnd, cmd);
            }
            if let Some(r) = old.and_then(|cmd| frame.layout.borrow().button(cmd)) {
                frame.invalidate_rect(r);
            }
        }
        WM_CAPTURECHANGED => {
            frame.end_drag(false);
            if let Some(cmd) = frame.pressed.take() {
                if cmd.divider() {
                    frame.set_live_resize(false);
                }
                frame.invalidate();
            }
        }
        WM_CANCELMODE | WM_RBUTTONDOWN if frame.cancel_drag() => return 0,
        WM_MBUTTONUP => {
            let pt = coords(lp);
            if let Some(Cmd::Tab(i) | Cmd::CloseTab(i)) = frame.layout.borrow().hit(pt.x, pt.y) {
                invoke(hwnd, Cmd::CloseTab(i));
            }
        }
        WM_CONTEXTMENU => {
            if wp as HWND == hwnd {
                let pt = context_point(hwnd, lp);
                let mut client = pt;
                ScreenToClient(hwnd, &mut client);
                if let Some(Cmd::Tab(i) | Cmd::CloseTab(i)) =
                    frame.layout.borrow().hit(client.x, client.y)
                {
                    queue(hwnd, Event::TabMenu(i, pt));
                }
            } else if let Some(s) = frame.sidebar.as_ref().filter(|s| s.is_list(wp as HWND)) {
                s.context(hwnd, wp as HWND, lp);
            } else if wp as HWND == frame.editor.get() || wp as HWND == frame.preview.get() {
                SetFocus(wp as HWND);
                queue(hwnd, Event::Context(context_point(wp as HWND, lp)));
            } else {
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    // Exercise actual buffered painting without covering the user's desktop.
    unsafe fn show_offscreen(frame: &Frame) {
        let s = frame.scale.get();
        SetWindowPos(
            frame.hwnd,
            HWND_BOTTOM,
            GetSystemMetrics(SM_XVIRTUALSCREEN) - s.px(1500),
            0,
            s.px(1280),
            s.px(720),
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }

    #[test]
    fn buffered_notes_clear_rows_removed_by_a_list_reset() {
        let _guard = edit::test_ui();
        let (_data, window) = crate::window::tests::test_pro();
        let frame = &window.frame;
        let notes = frame.sidebar.as_ref().unwrap().notes;
        unsafe {
            show_offscreen(frame);
            let mut r = RECT::default();
            GetClientRect(notes, &mut r);
            let dest = GetDC(notes);
            let dc = CreateCompatibleDC(dest);
            let bitmap = CreateCompatibleBitmap(dest, r.right, r.bottom);
            let old = SelectObject(dc, bitmap);
            let x = frame.scale.get().px(16);
            let y = frame.scale.get().px(31);
            sidebar::paint_notes(notes, frame.hwnd, dc, r);
            let selected = GetPixel(dc, x, y);
            SendMessageW(notes, LB_RESETCONTENT, 0, 0);
            sidebar::paint_notes(notes, frame.hwnd, dc, r);
            let empty = GetPixel(dc, x, y);
            SelectObject(dc, old);
            DeleteObject(bitmap);
            DeleteDC(dc);
            ReleaseDC(notes, dest);
            let colors = Palette::for_display(&frame.screen.borrow());
            assert_eq!(selected, colors.soft);
            assert_eq!(empty, colors.paper);
        }
    }

    #[test]
    fn switching_notes_buffers_both_panes() {
        use crate::command::LibraryCmd;
        let _guard = edit::test_ui();
        let (_data, mut window) = crate::window::tests::test_pro();
        window.copy_into_book("다른 노트", "본문").unwrap();
        window.set_view(View::Split).unwrap();
        let notes = window.frame.sidebar.as_ref().unwrap().notes;
        unsafe {
            show_offscreen(&window.frame);
            UpdateWindow(notes);
            let selected = SendMessageW(notes, LB_GETCURSEL, 0, 0) as usize;
            assert!(window
                .select_library_item(LibraryCmd::Note(1 - selected))
                .unwrap());
            let frame = &window.frame;
            for (hwnd, pending) in [frame.editor.get(), frame.preview.get()]
                .into_iter()
                .zip(&frame.pending_paint)
            {
                assert_eq!(pending.get(), hwnd);
                UpdateWindow(hwnd);
                assert!(pending.get().is_null());
            }
            assert_eq!(
                SendMessageW(notes, LB_GETCURSEL, 0, 0) as usize,
                1 - selected
            );
        }
    }

    #[test]
    fn wheel_zoom_buffers_both_panes_until_the_next_paint() {
        let _guard = edit::test_ui();
        let (_data, mut window) = crate::window::tests::test_pro();
        window.source().replace(&"확대 축소 abc\r".repeat(100));
        window.set_view(View::Split).unwrap();
        let frame = &window.frame;
        let panes = [frame.editor.get(), frame.preview.get()];
        unsafe {
            show_offscreen(frame);
            for hwnd in panes {
                assert_ne!(IsWindowVisible(hwnd), 0);
                UpdateWindow(hwnd);
            }
            for zoom in [110, 120, 110, 100] {
                window.quick_zoom(zoom);
            }
            for (hwnd, pending) in panes.into_iter().zip(&frame.pending_paint) {
                assert_eq!(pending.get(), hwnd);
                assert_ne!(GetUpdateRect(hwnd, null_mut(), 0), 0);
                UpdateWindow(hwnd);
                assert!(pending.get().is_null());
                assert_eq!(GetUpdateRect(hwnd, null_mut(), 0), 0);
            }
        }
    }

    unsafe fn assert_resize_frame(frame: &Frame) {
        let cover = frame.resize_cover;
        assert_ne!(IsWindowVisible(cover), 0);
        assert_eq!(GetWindow(frame.hwnd, GW_CHILD), cover);
        let mut bounds = RECT::default();
        GetClientRect(cover, &mut bounds);
        let area = frame.layout.borrow().area;
        assert_eq!((bounds.right, bounds.bottom), (area.w, area.h));
        for h in [frame.hwnd, cover, frame.editor.get(), frame.preview.get()] {
            assert_eq!(GetUpdateRect(h, null_mut(), 0), 0);
        }
    }

    #[test]
    fn window_edge_resize_grows_the_cover_without_compositing_the_parent() {
        let _guard = edit::test_ui();
        let (_data, mut window) = crate::window::tests::test_pro();
        window.set_view(View::Split).unwrap();
        let frame = &window.frame;
        let hwnd = frame.hwnd;
        unsafe {
            show_offscreen(frame);
            let sidebar = frame.sidebar.as_ref().unwrap();
            sidebar.begin_rename(frame, 0, "이름 수정 중");
            let style = || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let initial = style();
            SendMessageW(hwnd, WM_ENTERSIZEMOVE, 0, 0);
            assert_eq!(style(), initial);
            let mut bounds = RECT::default();
            GetWindowRect(hwnd, &mut bounds);
            // Shrink first so the growth step stays below the system's
            // maximum tracking width even on a 1280-pixel desktop.
            for dx in [-24, 12] {
                bounds.right += dx;
                SendMessageW(
                    hwnd,
                    WM_SIZING,
                    WMSZ_RIGHT as usize,
                    (&mut bounds as *mut RECT) as isize,
                );
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    0,
                    0,
                    bounds.right - bounds.left,
                    bounds.bottom - bounds.top,
                    SWP_NOZORDER | SWP_NOMOVE | SWP_NOACTIVATE,
                );
                assert!(frame.live_resize.get());
                assert_resize_frame(frame);
                assert_eq!(
                    GetWindow(frame.resize_cover, GW_HWNDNEXT),
                    sidebar.book_name
                );
                assert_eq!(style() & WS_EX_COMPOSITED, 0);
                assert_eq!(frame.layout.borrow().area.w, bounds.right - bounds.left);
            }
            SendMessageW(hwnd, WM_EXITSIZEMOVE, 0, 0);
            assert!(!frame.live_resize.get());
            assert_eq!(IsWindowVisible(frame.resize_cover), 0);
            assert_eq!(style(), initial);
        }
    }

    #[test]
    fn divider_drags_resize_native_controls_and_restore_painting_on_capture_loss() {
        let _guard = edit::test_ui();
        let (_data, mut window) = crate::window::tests::test_pro();
        window.set_view(View::Split).unwrap();
        window.quick_zoom(150);
        let frame = &window.frame;
        let hwnd = frame.hwnd;
        unsafe {
            show_offscreen(frame);
            let s = frame.scale.get();
            let style = || GetWindowLongW(hwnd, GWL_EXSTYLE);
            let initial = style();
            for cmd in [Cmd::BooksDivider, Cmd::NotesDivider, Cmd::Divider] {
                let grip = frame.layout.borrow().button(cmd).unwrap();
                let start = ((grip.mid_y() << 16) | grip.mid_x()) as isize;
                let end = start + s.px(48) as isize;
                SendMessageW(hwnd, WM_LBUTTONDOWN, 1, start);
                assert_eq!(GetCapture(), hwnd);
                assert_ne!(style() as u32 & WS_EX_COMPOSITED, 0);
                SendMessageW(hwnd, WM_MOUSEMOVE, 1, end);
                assert_resize_frame(frame);
                assert!(frame.layout.borrow().button(cmd).unwrap().x > grip.x);
                for child in [frame.editor.get(), frame.preview.get()] {
                    let mut client = RECT::default();
                    let mut text = RECT::default();
                    GetClientRect(child, &mut client);
                    SendMessageW(child, EM_GETRECT, 0, (&mut text as *mut RECT) as isize);
                    assert_eq!((text.right, text.bottom), (client.right, client.bottom));
                }
                if cmd == Cmd::NotesDivider {
                    ReleaseCapture();
                } else {
                    SendMessageW(hwnd, WM_LBUTTONUP, 0, end);
                }
                assert_eq!(style(), initial);
                assert_eq!(IsWindowVisible(frame.resize_cover), 0);
                assert!(frame.pressed.get().is_none());
            }
        }
    }

    #[test]
    fn pro_keeps_a_border_when_positioned_at_a_corner_without_snap() {
        let _guard = edit::test_ui();
        let (_data, window) = crate::window::tests::test_pro();
        let frame = &window.frame;
        unsafe {
            let work = frame.work_area().unwrap();
            for (offset, expected) in [(0, PRO_BORDER), (20, 0)] {
                assert_ne!(
                    SetWindowPos(
                        frame.hwnd,
                        null_mut(),
                        work.left + offset,
                        work.top + offset,
                        frame.scale.get().px(500),
                        frame.scale.get().px(330),
                        SWP_NOZORDER | SWP_NOACTIVATE
                    ),
                    0
                );
                assert_eq!(frame.border_width(), expected);
            }
        }
    }
}
