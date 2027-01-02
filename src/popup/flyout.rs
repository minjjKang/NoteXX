//! Non-activating Win32 flyout. The editor keeps its caret, selection and IME
//! focus while the menu is tracking. Every window in this module is short lived.
use super::{glyph, Popup};
use crate::{
    command::Cmd,
    document::wide,
    layout::{Rect, Scale},
    paint::{Fonts, Palette},
};
use std::{
    cell::Cell,
    mem::size_of,
    ptr::{null, null_mut},
    sync::OnceLock,
    time::{Duration, Instant},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{HWND, POINT, SIZE},
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

// Toolbar popups form one menu strip. Hover changes menus, while ordinary
// toolbar commands require a click. A click following a hover must not close
// the newly opened menu.
fn redirect(current: crate::command::Menu, action: Cmd, click: bool) -> Option<Cmd> {
    (action != Cmd::Show(current) && (click || matches!(action, Cmd::Show(_)))).then_some(action)
}

const CLASS: *const u16 = w!("NoteXX.Flyout.1");

struct Geometry {
    area: Rect,
    boxes: Vec<Rect>,
    scale: Scale,
    max_offset: i32,
    padding: i32,
}

impl Geometry {
    fn build(menu: &Popup, s: Scale, work: Rect, anchor: POINT, up: bool, measured: i32) -> Self {
        let p = |n| s.px(n);
        let choices = menu
            .rows
            .iter()
            .any(|row| matches!(row.cmd, Some(Cmd::Choice(_))));
        let min_w = if menu.tiles != 0 {
            p(290)
        } else if choices {
            p(140)
        } else {
            p(180)
        };
        let w = measured.max(min_w).min(p(442)).min(work.w);
        let padding = p(5);
        let mut y = padding;
        let mut boxes = Vec::with_capacity(menu.rows.len());
        for (i, row) in menu.rows.iter().enumerate() {
            if i < menu.tiles {
                let x = |n: usize| padding + (w - 2 * padding) * n as i32 / menu.tiles as i32;
                boxes.push(Rect::new(x(i), y, x(i + 1) - x(i), p(57)));
                if i + 1 == menu.tiles {
                    y += p(57);
                }
            } else {
                let h = p(if row.cmd.is_some() { 34 } else { 9 });
                boxes.push(Rect::new(padding, y, w - 2 * padding, h));
                y += h;
            }
        }
        let full = y + padding;
        let height = full.min(work.h).min(if choices { p(385) } else { p(648) });
        let x = anchor.x.clamp(work.x, (work.right() - w).max(work.x));
        let below = anchor.y + p(3);
        let above = anchor.y - p(3) - height;
        let fits_above = above >= work.y;
        let overflows_below = below + height > work.bottom();
        let use_top = if up {
            fits_above || overflows_below
        } else {
            fits_above && overflows_below
        };
        let ideal = if use_top { above } else { below };
        let y = ideal.clamp(work.y, (work.bottom() - height).max(work.y));
        Self {
            area: Rect::new(x, y, w, height),
            boxes,
            scale: s,
            max_offset: full - height,
            padding,
        }
    }
    fn thumb(&self, offset: i32) -> Option<Rect> {
        if self.max_offset == 0 {
            return None;
        }
        let track = self.area.h - 2 * self.padding;
        let size = ((track as i64 * track as i64 / (track + self.max_offset) as i64) as i32)
            .max(self.scale.px(22))
            .min(track);
        let y =
            self.padding + ((track - size) as i64 * offset as i64 / self.max_offset as i64) as i32;
        Some(Rect::new(
            self.area.w - self.scale.px(7),
            y,
            self.scale.px(3),
            size,
        ))
    }
    fn scroll_into_view(&self, index: usize, offset: i32) -> i32 {
        let Some(r) = self.boxes.get(index) else {
            return offset;
        };
        let min = r.bottom() + self.padding - self.area.h;
        let max = r.y - self.padding;
        offset.max(min).min(max).clamp(0, self.max_offset)
    }
}

struct Surface<'a> {
    menu: &'a Popup,
    layout: Geometry,
    fonts: Fonts,
    colors: Palette,
    hot: Cell<Option<usize>>,
    down: Cell<Option<usize>>,
    offset: Cell<i32>,
    cancel: Cell<bool>,
    focus: Cell<bool>,
}
impl Surface<'_> {
    fn enabled(&self, i: usize) -> bool {
        self.menu
            .rows
            .get(i)
            .is_some_and(|r| r.enabled && r.cmd.is_some())
    }
    fn hit(&self, x: i32, y: i32) -> Option<usize> {
        if y < self.layout.padding || y >= self.layout.area.h - self.layout.padding {
            return None;
        }
        let y = y + self.offset.get();
        self.layout
            .boxes
            .iter()
            .position(|r| r.hit(x, y))
            .filter(|&i| self.enabled(i))
    }
    fn select(&self, pos: Option<usize>, keys: bool) {
        self.hot.set(pos);
        self.focus.set(keys);
        if let Some(i) = pos.filter(|_| keys) {
            self.offset
                .set(self.layout.scroll_into_view(i, self.offset.get()));
        }
    }
    fn navigate(&self, backwards: bool, page: bool) -> Option<usize> {
        let n = self.menu.rows.len();
        let mut i = self
            .hot
            .get()
            .or_else(|| self.menu.rows.iter().position(|r| r.checked));
        if page {
            let step = (self.layout.area.h / self.layout.scale.px(34) - 1).max(1) as usize;
            let next = if backwards {
                i.unwrap_or(0).saturating_sub(step)
            } else {
                (i.unwrap_or(0) + step).min(n.saturating_sub(1))
            };
            if self.enabled(next) {
                return Some(next);
            }
            i = Some(next);
        }
        let mut at = i.unwrap_or(if backwards { 0 } else { n.saturating_sub(1) });
        for _ in 0..n {
            at = if backwards {
                (at + n - 1) % n
            } else {
                (at + 1) % n
            };
            if self.enabled(at) {
                return Some(at);
            }
        }
        None
    }
    fn letter(&self, ch: char, prefix: &mut String) -> Option<Cmd> {
        if let Some(row) = self
            .menu
            .rows
            .iter()
            .find(|r| r.enabled && r.mnemonic == Some(ch))
        {
            return row.cmd;
        }
        prefix.push(ch.to_ascii_lowercase());
        let matches = |text: &str| {
            self.menu
                .rows
                .iter()
                .position(|r| r.enabled && r.name.to_lowercase().starts_with(text))
        };
        let mut i = matches(prefix);
        if i.is_none() {
            prefix.clear();
            prefix.push(ch.to_ascii_lowercase());
            i = matches(prefix);
        }
        if i.is_some() {
            self.select(i, true);
        }
        None
    }
}

unsafe fn measure(owner: HWND, menu: &Popup, fonts: &Fonts, s: Scale) -> i32 {
    let dc = GetDC(owner);
    if dc.is_null() {
        return s.px(280);
    }
    let old = SelectObject(dc, fonts.text);
    let width = |text: &str| {
        let t = wide(text);
        let mut size = SIZE::default();
        GetTextExtentPoint32W(dc, t.as_ptr(), (t.len() - 1) as i32, &mut size);
        size.cx
    };
    let mut result = 0;
    for r in menu.rows.iter().skip(menu.tiles) {
        let gap = if r.key.is_empty() { s.px(70) } else { s.px(98) };
        result = result.max(width(&r.name) + width(&r.key) + gap);
    }
    SelectObject(dc, old);
    ReleaseDC(owner, dc);
    result
}

impl Surface<'_> {
    unsafe fn paint(&self, hwnd: HWND) {
        let mut ps = PAINTSTRUCT::default();
        let dst = BeginPaint(hwnd, &mut ps);
        let bounds = self.layout.area;
        let (w, h) = (bounds.w, bounds.h);
        let mem = CreateCompatibleDC(dst);
        let bitmap = CreateCompatibleBitmap(dst, w, h);
        let buffered = !mem.is_null() && !bitmap.is_null();
        let dc = if buffered { mem } else { dst };
        let old = if buffered {
            SelectObject(mem, bitmap)
        } else {
            null_mut()
        };
        let saved = SaveDC(dc);
        let brush = GetStockObject(DC_BRUSH);
        SelectObject(dc, brush);
        SelectObject(dc, GetStockObject(NULL_PEN));
        SetBkMode(dc, TRANSPARENT as i32);
        let p = |v| self.layout.scale.px(v);
        let c = self.colors;
        let f = &self.fonts;
        let fill = |r: Rect, color: u32, radius: i32| {
            SetDCBrushColor(dc, color);
            if radius == 0 {
                FillRect(dc, &r.raw(), brush);
            } else {
                RoundRect(
                    dc,
                    r.x,
                    r.y,
                    r.right() + 1,
                    r.bottom() + 1,
                    p(2 * radius),
                    p(2 * radius),
                );
            }
        };
        let text = |r: Rect, label: &str, font: HFONT, ink: u32, align: u32| {
            if r.w <= 0 || r.h <= 0 || label.is_empty() {
                return;
            }
            SelectObject(dc, font);
            SetTextColor(dc, ink);
            DrawTextW(
                dc,
                wide(label).as_ptr(),
                -1,
                &mut r.raw(),
                DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS | align,
            );
        };
        fill(Rect::new(0, 0, w, h), c.base, 0);
        let pad = self.layout.padding;
        IntersectClipRect(dc, 0, pad, w, h - pad);
        let overflow = self.layout.max_offset > 0;
        for (i, (entry, b)) in self.menu.rows.iter().zip(&self.layout.boxes).enumerate() {
            let mut r = *b;
            r.y -= self.offset.get();
            if r.bottom() < pad {
                continue;
            }
            if r.y >= h - pad {
                break;
            }
            if overflow && i >= self.menu.tiles {
                r.w -= p(7);
            }
            let Some(cmd) = entry.cmd else {
                fill(Rect::new(r.x + p(8), r.mid_y(), r.w - p(16), 1), c.line, 0);
                continue;
            };
            let active = self.hot.get() == Some(i) && entry.enabled;
            let ink = if entry.enabled { c.ink } else { c.muted };
            let secondary = if entry.enabled { c.dim } else { c.muted };
            let icon = if entry.checked {
                "\u{e73e}"
            } else {
                glyph(cmd)
            };
            let tint = if entry.checked || active {
                c.accent
            } else {
                ink
            };
            let rect = r.inset(p(1), p(1));
            if active {
                fill(
                    rect,
                    if self.down.get() == Some(i) {
                        c.pressed
                    } else {
                        c.hover
                    },
                    5,
                );
            } else if entry.checked && matches!(cmd, Cmd::Choice(_)) {
                fill(rect, c.soft, 5);
            }
            if active && self.focus.get() {
                fill(
                    Rect::new(rect.x + p(1), rect.mid_y() - p(8), p(3), p(16)),
                    c.accent,
                    2,
                );
            }
            if i < self.menu.tiles {
                text(
                    Rect::new(r.x, r.y + p(4), r.w, p(28)),
                    icon,
                    f.large,
                    tint,
                    DT_CENTER,
                );
                text(
                    Rect::new(r.x, r.y + p(31), r.w, p(21)),
                    &entry.name,
                    f.small,
                    ink,
                    DT_CENTER,
                );
            } else {
                if let Cmd::Library(crate::command::LibraryCmd::BookColor(Some(color))) = cmd {
                    let dot = Rect::new(r.x + p(12), r.mid_y() - p(7), p(14), p(14));
                    fill(dot, crate::paint::rgb(color), 7);
                    if entry.checked {
                        fill(dot.inset(p(4), p(4)), c.paper, 3);
                    }
                } else {
                    text(
                        Rect::new(r.x + p(6), r.y, p(26), r.h),
                        icon,
                        f.icon,
                        tint,
                        DT_CENTER,
                    );
                }
                let key_space = if entry.key.is_empty() {
                    0
                } else {
                    SelectObject(dc, f.small);
                    let t = wide(&entry.key);
                    let mut size = SIZE::default();
                    GetTextExtentPoint32W(dc, t.as_ptr(), (t.len() - 1) as i32, &mut size);
                    size.cx + p(18)
                };
                text(
                    Rect::new(r.x + p(38), r.y, r.w - p(50) - key_space, r.h),
                    &entry.name,
                    f.text,
                    ink,
                    DT_LEFT,
                );
                text(
                    Rect::new(r.right() - p(13) - key_space, r.y, key_space, r.h),
                    &entry.key,
                    f.small,
                    secondary,
                    DT_RIGHT,
                );
            }
        }
        if let Some(thumb) = self.layout.thumb(self.offset.get()) {
            fill(thumb, c.muted, 2);
        }
        RestoreDC(dc, saved);
        if buffered {
            BitBlt(dst, 0, 0, w, h, mem, 0, 0, SRCCOPY);
            SelectObject(mem, old);
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        if !mem.is_null() {
            DeleteDC(mem);
        }
        EndPaint(hwnd, &ps);
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        WM_NCCALCSIZE => return 0,
        WM_NCHITTEST => return HTCLIENT as isize,
        WM_ERASEBKGND => return 1,
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
        _ => (),
    }
    // track() clears this pointer before the borrowed surface leaves scope.
    let data = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Surface<'_>;
    if let Some(view) = data.as_ref() {
        match msg {
            WM_PAINT => {
                view.paint(hwnd);
                return 0;
            }
            WM_CAPTURECHANGED | WM_CLOSE | WM_CANCELMODE | WM_DISPLAYCHANGE | WM_DPICHANGED => {
                view.cancel.set(true);
                PostMessageW(hwnd, WM_NULL, 0, 0);
                return 0;
            }
            _ => (),
        }
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

struct Window(HWND);
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.0, GWLP_USERDATA, 0);
            if GetCapture() == self.0 {
                ReleaseCapture();
            }
            DestroyWindow(self.0);
        }
    }
}

fn register() -> bool {
    static READY: OnceLock<bool> = OnceLock::new();
    *READY.get_or_init(|| unsafe {
        RegisterClassW(&WNDCLASSW {
            hInstance: GetModuleHandleW(null()),
            style: CS_DROPSHADOW,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpfnWndProc: Some(procedure),
            lpszClassName: CLASS,
            ..Default::default()
        }) != 0
    })
}

pub(super) fn track(
    menu: &Popup,
    owner: HWND,
    at: POINT,
    up: bool,
    dark: bool,
) -> Result<Option<Cmd>, ()> {
    if !register() || menu.rows.is_empty() {
        return Err(());
    }
    unsafe {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut info) == 0 {
            return Err(());
        }
        let b = info.rcWork;
        let dpi = Scale(GetDpiForWindow(owner).max(96) as i32);
        let work = Rect::new(b.left, b.top, b.right - b.left, b.bottom - b.top)
            .inset(dpi.px(5), dpi.px(5));
        if work.w < dpi.px(120) || work.h < dpi.px(70) {
            return Err(());
        }
        let fonts = Fonts::new(dpi);
        let layout = Geometry::build(menu, dpi, work, at, up, measure(owner, menu, &fonts, dpi));
        let r = layout.area;
        let checked = menu.rows.iter().position(|row| row.checked);
        let offset = checked.map_or(0, |i| {
            (layout.boxes[i].mid_y() - r.h / 2).clamp(0, layout.max_offset)
        });
        let view = Surface {
            menu,
            layout,
            fonts,
            colors: crate::frame::palette(owner, dark),
            hot: Cell::new(None),
            down: Cell::new(None),
            offset: Cell::new(offset),
            cancel: Cell::new(false),
            focus: Cell::new(false),
        };
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            CLASS,
            w!("NoteXX"),
            WS_POPUP | WS_THICKFRAME,
            r.x,
            r.y,
            r.w,
            r.h,
            owner,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        if hwnd.is_null() {
            return Err(());
        }
        // The guard drops before view, also on early return from the message pump.
        let _guard = Window(hwnd);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&view as *const Surface<'_>) as isize);
        let attr = |key: i32, value: i32| {
            DwmSetWindowAttribute(hwnd, key as u32, (&value as *const i32).cast(), 4);
        };
        attr(DWMWA_USE_IMMERSIVE_DARK_MODE, dark as i32);
        attr(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
        attr(DWMWA_BORDER_COLOR, view.colors.line as i32);
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            r.x,
            r.y,
            r.w,
            r.h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
        );
        UpdateWindow(hwnd);
        SetCapture(hwnd);
        if GetCapture() != hwnd {
            return Err(());
        }
        Ok(view.pump(hwnd, owner))
    }
}

impl Surface<'_> {
    unsafe fn pump(&self, hwnd: HWND, owner: HWND) -> Option<Cmd> {
        let s = self.layout.scale;
        let mut prefix = String::new();
        let mut last_key = Instant::now();
        let mut dragging: Option<(i32, i32)> = None;
        let mut origin = POINT::default();
        ClientToScreen(hwnd, &mut origin);
        let mut last_pointer = POINT::default();
        GetCursorPos(&mut last_pointer);
        while !self.cancel.get() && GetCapture() == hwnd {
            let mut msg = MSG::default();
            let result = GetMessageW(&mut msg, null_mut(), 0, 0);
            if result <= 0 {
                if result == 0 {
                    PostQuitMessage(msg.wParam as i32);
                }
                break;
            }
            if self.cancel.get() || GetCapture() != hwnd {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
                break;
            }
            let (x, y) = (msg.pt.x - origin.x, msg.pt.y - origin.y);
            if let Some(current) = self.menu.bar {
                let click = msg.message == WM_LBUTTONDOWN;
                let moved = msg.message == WM_MOUSEMOVE && dragging.is_none();
                if (click || moved) && !self.layout.area.hit(msg.pt.x, msg.pt.y) {
                    if let Some(action) = crate::frame::toolbar_at(owner, msg.pt) {
                        if action == Cmd::Show(current) && click {
                            continue;
                        }
                        if let Some(next) = redirect(current, action, click) {
                            return Some(next);
                        }
                    }
                }
            }
            let hot = self.hit(x, y);
            let old = (
                self.hot.get(),
                self.down.get(),
                self.offset.get(),
                self.focus.get(),
            );
            match msg.message {
                WM_MOUSEMOVE => {
                    if let Some((start, offset)) = dragging {
                        if let Some(thumb) = self.layout.thumb(offset) {
                            let length =
                                (self.layout.area.h - 2 * self.layout.padding - thumb.h).max(1);
                            let delta =
                                (y - start) as i64 * self.layout.max_offset as i64 / length as i64;
                            self.offset.set(
                                (offset as i64 + delta).clamp(0, self.layout.max_offset as i64)
                                    as i32,
                            );
                        }
                    } else if msg.pt.x != last_pointer.x || msg.pt.y != last_pointer.y {
                        self.select(hot, false);
                    }
                    last_pointer = msg.pt;
                }
                WM_MOUSEWHEEL => {
                    let delta = (msg.wParam >> 16) as i16 as i32;
                    self.offset.set(
                        (self.offset.get() - delta * s.px(102) / 120)
                            .clamp(0, self.layout.max_offset),
                    );
                    self.select(self.hit(x, y), false);
                }
                WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                    if !self.layout.area.hit(msg.pt.x, msg.pt.y) {
                        break;
                    }
                    if let Some(thumb) = self.layout.thumb(self.offset.get()) {
                        if x >= thumb.x - s.px(3) {
                            if y >= thumb.y && y < thumb.bottom() {
                                dragging = Some((y, self.offset.get()));
                            } else {
                                let step = self.layout.area.h - s.px(45);
                                let offset =
                                    self.offset.get() + if y < thumb.y { -step } else { step };
                                self.offset.set(offset.clamp(0, self.layout.max_offset));
                            }
                            self.select(None, false);
                            redraw(hwnd);
                            continue;
                        }
                    }
                    self.select(hot, false);
                    self.down.set(hot);
                }
                WM_LBUTTONUP | WM_RBUTTONUP => {
                    if dragging.take().is_none() {
                        if let Some(i) = self.down.take().filter(|i| Some(*i) == hot) {
                            return self.menu.rows[i].cmd;
                        }
                    }
                }
                WM_MBUTTONDOWN | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN | WM_CANCELMODE => break,
                WM_SYSKEYDOWN if msg.wParam as u16 == VK_F10 || msg.wParam as u16 == VK_MENU => {
                    break
                }
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    let key = msg.wParam as u16;
                    let held = |k: u16| GetKeyState(k as i32) < 0;
                    let (ctrl, shift, alt) = (held(VK_CONTROL), held(VK_SHIFT), held(VK_MENU));
                    if ctrl || alt || matches!(key, VK_DELETE | VK_F3 | VK_F5) {
                        if let Some(cmd) = self.menu.shortcut(key, ctrl, shift, alt) {
                            return Some(cmd);
                        }
                        if key != VK_ESCAPE {
                            continue;
                        }
                    }
                    match key {
                        VK_ESCAPE | VK_F10 | VK_MENU => break,
                        VK_RETURN | VK_SPACE => {
                            if let Some(i) = self
                                .hot
                                .get()
                                .or_else(|| self.menu.rows.iter().position(|r| r.checked))
                            {
                                if self.enabled(i) {
                                    return self.menu.rows[i].cmd;
                                }
                            }
                        }
                        VK_TAB | VK_UP | VK_DOWN | VK_RIGHT | VK_LEFT | VK_PRIOR | VK_NEXT => {
                            let back = matches!(key, VK_UP | VK_LEFT | VK_PRIOR)
                                || (key == VK_TAB && shift);
                            self.select(
                                self.navigate(back, matches!(key, VK_PRIOR | VK_NEXT)),
                                true,
                            );
                        }
                        VK_HOME => {
                            self.select((0..self.menu.rows.len()).find(|&i| self.enabled(i)), true)
                        }
                        VK_END => self.select(
                            (0..self.menu.rows.len()).rev().find(|&i| self.enabled(i)),
                            true,
                        ),
                        _ if (VK_A..=VK_Z).contains(&key) || (VK_0..=VK_9).contains(&key) => {
                            if last_key.elapsed() > Duration::from_millis(950) {
                                prefix.clear();
                            }
                            last_key = Instant::now();
                            if let Some(cmd) = self.letter(key as u8 as char, &mut prefix) {
                                return Some(cmd);
                            }
                        }
                        _ => (),
                    }
                }
                WM_CHAR | WM_SYSCHAR | WM_KEYUP | WM_SYSKEYUP | WM_CONTEXTMENU => (),
                _ => {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            if old
                != (
                    self.hot.get(),
                    self.down.get(),
                    self.offset.get(),
                    self.focus.get(),
                )
            {
                redraw(hwnd);
            }
        }
        None
    }
}
unsafe fn redraw(hwnd: HWND) {
    InvalidateRect(hwnd, null(), 0);
    UpdateWindow(hwnd);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_hover_and_click_switch_without_dismissing_first() {
        use crate::command::Menu;
        for from in [
            Menu::File,
            Menu::Edit,
            Menu::View,
            Menu::Heading,
            Menu::Format,
        ] {
            for to in [
                Menu::File,
                Menu::Edit,
                Menu::View,
                Menu::Heading,
                Menu::Format,
            ] {
                for click in [false, true] {
                    assert_eq!(
                        redirect(from, Cmd::Show(to), click),
                        (from != to).then_some(Cmd::Show(to))
                    );
                }
            }
            assert_eq!(redirect(from, Cmd::Panel, false), None);
            assert_eq!(redirect(from, Cmd::Panel, true), Some(Cmd::Panel));
        }
    }
    #[test]
    fn choices_scroll_to_first_and_last_on_a_left_monitor() {
        let mut list = Popup::new();
        for i in 0..365 {
            list.check(&format!("글꼴 {i}"), Cmd::Choice(i), i == 213);
        }
        for dpi in [96, 120, 144, 192, 240] {
            let s = Scale(dpi);
            let work = Rect::new(-1584, -280, 1570, 882);
            for at in [
                POINT { x: -1553, y: -279 },
                POINT { x: -15, y: 601 },
                POINT { x: -851, y: 123 },
            ] {
                for up in [false, true] {
                    let g = Geometry::build(&list, s, work, at, up, s.px(300));
                    assert!(g.area.x >= work.x && g.area.right() <= work.right());
                    assert!(g.area.y >= work.y && g.area.bottom() <= work.bottom());
                    assert_eq!(g.scroll_into_view(0, g.max_offset), 0);
                    assert_eq!(g.scroll_into_view(list.rows.len() - 1, 0), g.max_offset);
                    assert_eq!(g.thumb(0).unwrap().y, g.padding);
                    assert_eq!(
                        g.thumb(g.max_offset).unwrap().bottom(),
                        g.area.h - g.padding
                    );
                    let middle = g.scroll_into_view(213, 0);
                    assert!(g.boxes[213].bottom() - middle <= g.area.h - g.padding);
                    assert!(g.boxes[213].y - middle >= g.padding);
                }
            }
        }
    }

    #[test]
    fn context_tiles_share_one_row_and_leave_room_for_separators() {
        let mut menu = Popup::new();
        for cmd in [Cmd::Cut, Cmd::Copy, Cmd::Paste, Cmd::Delete] {
            menu.item("동작", cmd);
        }
        menu.quick_actions();
        menu.sep();
        menu.item("실행 취소(&U)\tCtrl+Z", Cmd::Undo);
        for dpi in [96, 120, 144, 192, 240] {
            let g = Geometry::build(
                &menu,
                Scale(dpi),
                Rect::new(0, 0, 1000, 700),
                POINT { x: 950, y: 672 },
                false,
                170,
            );
            assert!(g.area.bottom() <= 672);
            assert_eq!(g.area.right(), 1000);
            assert!(g.thumb(0).is_none());
            assert_eq!(g.boxes[0].x, g.padding);
            for i in 1..4 {
                assert_eq!(g.boxes[i].x, g.boxes[i - 1].right());
                assert_eq!(g.boxes[i].y, g.boxes[0].y);
                assert!((g.boxes[i].w - g.boxes[0].w).abs() <= 1);
            }
            assert_eq!(g.boxes[3].bottom(), g.boxes[4].y);
            assert_eq!(g.boxes[4].bottom(), g.boxes[5].y);
            assert_eq!(g.boxes[5].bottom() + g.padding, g.area.h);
        }
    }
}
