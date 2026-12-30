//! Native list boxes keep scrolling, type-to-select, keyboard focus and the
//! accessible item names. Only their rows are drawn by NoteXX.
use super::*;
use crate::{command::LibraryCmd as Lib, layout::Row};

pub struct Sidebar {
    pub books: HWND,
    pub notes: HWND,
    pub filter: HWND,
    pub title: HWND,
    pub book_name: HWND,
    renaming: Cell<Option<usize>>,
}

impl Sidebar {
    pub(super) unsafe fn create(
        owner: HWND,
        filter: HWND,
        title: HWND,
        book_name: HWND,
    ) -> io::Result<Self> {
        let list = |name, id| {
            CreateWindowExW(
                0,
                w!("LISTBOX"),
                name,
                WS_CHILD
                    | WS_TABSTOP
                    | WS_VSCROLL
                    | WS_CLIPSIBLINGS
                    | (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS)
                        as u32,
                0,
                0,
                0,
                0,
                owner,
                id as HMENU,
                GetModuleHandleW(null()),
                null(),
            )
        };
        let books = list(w!("노트북"), 201);
        let notes = list(w!("노트"), 202);
        if books.is_null()
            || notes.is_null()
            || filter.is_null()
            || title.is_null()
            || book_name.is_null()
        {
            return Err(io::Error::last_os_error());
        }
        if SetWindowSubclass(notes, Some(notes_proc), 1, owner as usize) == 0
            || SetWindowSubclass(books, Some(books_proc), 1, owner as usize) == 0
        {
            return Err(io::Error::last_os_error());
        }
        SendMessageW(title, EM_SETLIMITTEXT, 240, 0);
        SetWindowSubclass(title, Some(field_proc), 1, owner as usize);
        SendMessageW(filter, EM_SETLIMITTEXT, 240, 0);
        SetWindowSubclass(filter, Some(field_proc), 1, owner as usize);
        SetWindowSubclass(book_name, Some(field_proc), 1, owner as usize);
        Ok(Self {
            books,
            notes,
            filter,
            title,
            book_name,
            renaming: Cell::new(None),
        })
    }
    pub fn contains(&self, hwnd: HWND) -> bool {
        self.is_list(hwnd) || hwnd == self.filter
    }
    pub fn is_list(&self, hwnd: HWND) -> bool {
        hwnd == self.books || hwnd == self.notes
    }
    pub(super) unsafe fn resize(&self, fonts: &Fonts, scale: Scale) {
        SendMessageW(self.book_name, WM_SETFONT, fonts.text as usize, 1);
        SendMessageW(self.title, WM_SETFONT, fonts.bold as usize, 1);
        SendMessageW(self.filter, WM_SETFONT, fonts.text as usize, 1);
        for (list, height) in [(self.books, 38), (self.notes, 62)] {
            SendMessageW(list, WM_SETFONT, fonts.text as usize, 0);
            SendMessageW(list, LB_SETITEMHEIGHT, 0, scale.px(height) as isize);
        }
    }
    pub fn sync(&self, view: &crate::layout::NotebookView, books: bool, notes: bool) {
        if books || self.renaming.get().is_some_and(|i| i != view.selected) {
            self.hide_rename();
        }
        fn set(list: HWND, rows: &[Row], selected: Option<usize>, reset: bool) {
            unsafe {
                let visible = IsWindowVisible(list) != 0;
                if reset {
                    if visible {
                        SendMessageW(list, WM_SETREDRAW, 0, 0);
                    }
                    SendMessageW(list, LB_RESETCONTENT, 0, 0);
                    for row in rows {
                        SendMessageW(list, LB_ADDSTRING, 0, wide(&row.name).as_ptr() as isize);
                    }
                }
                let index = selected.unwrap_or(usize::MAX);
                if SendMessageW(list, LB_GETCURSEL, 0, 0) as usize != index {
                    SendMessageW(list, LB_SETCURSEL, index, 0);
                }
                if reset && visible {
                    SendMessageW(list, WM_SETREDRAW, 1, 0);
                }
                if reset {
                    InvalidateRect(list, null(), 1);
                }
            }
        }
        set(self.books, &view.books, Some(view.selected), books);
        set(self.notes, &view.notes, view.current, notes);
    }

    pub fn begin_rename(&self, frame: &Frame, index: usize, name: &str) {
        self.renaming.set(Some(index));
        unsafe {
            SetWindowTextW(self.book_name, wide(name).as_ptr());
            self.position_rename(&frame.layout.borrow(), &frame.screen.borrow(), HWND_TOP);
            SetFocus(self.book_name);
            SendMessageW(self.book_name, EM_SETSEL, 0, -1);
        }
    }

    pub fn renaming(&self, index: usize) -> bool {
        self.renaming.get() == Some(index)
    }

    pub(super) unsafe fn position_rename(&self, layout: &Layout, display: &Display, above: HWND) {
        let Some(index) = self.renaming.get() else {
            return;
        };
        let p = |v| layout.scale.px(v);
        let list = layout.panes.book_list;
        let area = if let Some(selector) = layout.button(Cmd::Show(Menu::Books)) {
            Rect::new(
                selector.x + p(32),
                selector.y,
                selector.w - p(51),
                selector.h,
            )
        } else if let Some(row) = display
            .pro
            .as_ref()
            .and_then(|v| v.books.get(index))
            .filter(|_| list.w > 0)
        {
            let mut r = RECT::default();
            let get_row = |r: &mut RECT| {
                SendMessageW(self.books, LB_GETITEMRECT, index, (r as *mut RECT) as isize)
            };
            if get_row(&mut r) < 0 {
                self.hide_rename();
                return;
            }
            if r.top < 0 || r.bottom > list.h {
                SendMessageW(self.books, LB_SETTOPINDEX, index, 0);
                get_row(&mut r);
            }
            let bounds = Rect::new(
                list.x + r.left,
                list.y + r.top,
                r.right - r.left,
                r.bottom - r.top,
            );
            let area = row.book_area(bounds, layout.scale);
            Rect::new(area.x + p(32), area.y, area.w - p(36), area.h)
        } else {
            self.hide_rename();
            return;
        };
        let h = p(21);
        // Keep the rename field above its list but below the resize cover.
        let mut flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
        if above != HWND_TOP {
            flags |= SWP_NOREDRAW;
        }
        SetWindowPos(
            self.book_name,
            above,
            area.x,
            area.mid_y() - h / 2,
            area.w,
            h,
            flags,
        );
    }

    pub fn hide_rename(&self) {
        if self.renaming.take().is_some() {
            unsafe {
                ShowWindow(self.book_name, SW_HIDE);
            }
        }
    }

    pub fn cancel_rename(&self) {
        if self.renaming.get().is_some() {
            unsafe {
                SetFocus(if IsWindowVisible(self.books) != 0 {
                    self.books
                } else {
                    GetParent(self.book_name)
                });
            }
            self.hide_rename();
        }
    }
    pub fn select_cmd(&self, list: HWND, index: usize) -> Lib {
        if list == self.books {
            Lib::Book(index)
        } else {
            Lib::Note(index)
        }
    }
    pub fn redraw_note(&self, index: usize) {
        Self::redraw(self.notes, index);
    }
    pub(super) fn redraw(list: HWND, index: usize) {
        let mut rect = RECT::default();
        unsafe {
            if SendMessageW(
                list,
                LB_GETITEMRECT,
                index,
                (&mut rect as *mut RECT) as isize,
            ) >= 0
            {
                InvalidateRect(list, &rect, 0);
            }
        }
    }
    // LB_ITEMFROMPOINT returns the nearest item even in the empty space
    // below the last row. Check the real (possibly scrolled) item rectangle.
    pub(super) unsafe fn row_at(list: HWND, mut pt: POINT) -> Option<usize> {
        ScreenToClient(list, &mut pt);
        let xy = (pt.x as u16 as isize) | ((pt.y as u16 as isize) << 16);
        let idx = SendMessageW(list, LB_ITEMFROMPOINT, 0, xy);
        let mut r = RECT::default();
        (idx >> 16 == 0
            && SendMessageW(
                list,
                LB_GETITEMRECT,
                idx as usize,
                (&mut r as *mut RECT) as isize,
            ) >= 0
            && PtInRect(&r, pt) != 0)
            .then_some(idx as usize)
    }
    pub(super) unsafe fn context(&self, owner: HWND, list: HWND, lp: isize) {
        let mut pt = coords(lp);
        let index = if lp == -1 {
            let idx = SendMessageW(list, LB_GETCURSEL, 0, 0);
            let mut rect = RECT::default();
            SendMessageW(
                list,
                LB_GETITEMRECT,
                idx as usize,
                (&mut rect as *mut RECT) as isize,
            );
            pt = POINT {
                x: rect.left + 16,
                y: rect.bottom,
            };
            ClientToScreen(list, &mut pt);
            idx
        } else {
            let Some(idx) = Self::row_at(list, pt) else {
                return;
            };
            idx as isize
        };
        if index >= 0 {
            queue(
                owner,
                Event::LibraryMenu(self.select_cmd(list, index as usize), pt),
            );
        }
    }
}

// The inline edit is a sibling of the list box. Never let a scrolled row
// slide under an editor belonging to a different notebook.
unsafe extern "system" fn books_proc(
    hwnd: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    id: usize,
    parent: usize,
) -> isize {
    if matches!(msg, WM_VSCROLL | WM_MOUSEWHEEL) {
        let frame = FRAMES.with(|frames| frames.borrow().get(&(parent as HWND)).cloned());
        if let Some(sidebar) = frame.as_ref().and_then(|frame| frame.sidebar.as_ref()) {
            sidebar.cancel_rename();
        }
    } else if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(books_proc), id);
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

// A shorter notebook also needs the area below the last row cleared.
// Paint that background and the native owner-drawn rows in the same pass.
pub(super) unsafe fn paint_notes(hwnd: HWND, owner: HWND, dest: HDC, r: RECT) {
    if !dest.is_null() && r.left < r.right && r.top < r.bottom {
        let mut dc = null_mut();
        let buffer = BeginBufferedPaint(dest, &r, BPBF_COMPATIBLEBITMAP, null(), &mut dc);
        if buffer == 0 {
            dc = dest;
        }
        let brush = SendMessageW(owner, WM_CTLCOLORLISTBOX, dc as usize, hwnd as isize);
        FillRect(dc, &r, brush as HBRUSH);
        SendMessageW(hwnd, WM_PRINTCLIENT, dc as usize, PRF_CLIENT as isize);
        if buffer != 0 {
            EndBufferedPaint(buffer, 1);
        }
    }
}

// Capture on the frame before the native list can start changing selection
// as the pointer crosses other rows. Leave keyboard and scrollbar input native.
unsafe extern "system" fn notes_proc(
    hwnd: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    id: usize,
    parent: usize,
) -> isize {
    if msg == WM_ERASEBKGND {
        return 1;
    }
    if msg == WM_PAINT && wp == 0 {
        let mut ps = PAINTSTRUCT::default();
        let dest = BeginPaint(hwnd, &mut ps);
        paint_notes(hwnd, parent as HWND, dest, ps.rcPaint);
        EndPaint(hwnd, &ps);
        return 0;
    }
    if msg == WM_LBUTTONDOWN {
        let owner = parent as HWND;
        let mut pt = coords(lp);
        ClientToScreen(hwnd, &mut pt);
        if let Some(index) = Sidebar::row_at(hwnd, pt) {
            let frame = FRAMES.with(|frames| frames.borrow().get(&owner).cloned());
            if let Some(frame) = frame {
                ScreenToClient(owner, &mut pt);
                SetFocus(hwnd);
                SetCapture(owner);
                if GetCapture() == owner {
                    frame.start_note_drag(index, pt);
                    return 0;
                }
            }
        }
    } else if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(notes_proc), id);
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}
