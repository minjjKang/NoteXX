//! Mouse capture stays with the source frame. Only the drop is sent to the
//! application; hovering never switches documents or writes a note.
use super::*;
use crate::command::LibraryCmd;

pub(super) const HOST_CLASS: *const u16 = w!("NoteXX.LightTab.1");

// Rich Edit can keep sending EN_CHANGE and EN_SELCHANGE to its original
// parent after SetParent. Move this parent along with the control so edits
// reach the current frame even after the original frame has been destroyed.
pub(super) unsafe extern "system" fn host_proc(
    hwnd: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
) -> isize {
    match msg {
        WM_COMMAND | WM_NOTIFY | WM_CONTEXTMENU => SendMessageW(GetParent(hwnd), msg, wp, lp),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[derive(Clone, Copy)]
enum Source {
    Tab(HWND),
    Note { row: usize, revision: u64 },
}

#[derive(Clone, Copy)]
pub(super) struct Drag {
    source: Source,
    origin: POINT,
    active: bool,
    target: Option<(HWND, TabTarget)>,
}

fn frame_for(hwnd: HWND) -> Option<Rc<Frame>> {
    FRAMES.with(|frames| frames.borrow().get(&hwnd).cloned())
}

impl Frame {
    pub fn create_editor(&self) -> io::Result<(Edit, HWND)> {
        if self.sidebar.is_some() {
            let edit = Edit::create(self.hwnd, false)?;
            return Ok((edit, edit.0));
        }
        unsafe {
            let host = CreateWindowExW(
                WS_EX_CONTROLPARENT,
                HOST_CLASS,
                null(),
                WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                0,
                0,
                0,
                0,
                self.hwnd,
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            if host.is_null() {
                return Err(io::Error::last_os_error());
            }
            match Edit::plain(host) {
                Ok(edit) => Ok((edit, host)),
                Err(e) => {
                    DestroyWindow(host);
                    Err(e)
                }
            }
        }
    }

    pub(super) fn start_tab_drag(&self, index: usize, origin: POINT) {
        let editor = self.screen.borrow().tabs[index].editor;
        // Settings has a tab face but no document editor.
        if !editor.is_null() && unsafe { GetCapture() } == self.hwnd {
            self.drag.set(Some(Drag {
                source: Source::Tab(editor),
                origin,
                active: false,
                target: None,
            }));
        }
    }

    pub(super) fn start_note_drag(&self, row: usize, origin: POINT) {
        let revision = self.screen.borrow().pro.as_ref().unwrap().revision;
        self.drag.set(Some(Drag {
            source: Source::Note { row, revision },
            origin,
            active: false,
            target: None,
        }));
    }

    pub(super) fn dragging_note(&self) -> Option<usize> {
        match self.drag.get().filter(|drag| drag.active)?.source {
            Source::Note { row, .. } => Some(row),
            Source::Tab(_) => None,
        }
    }

    pub(super) fn dragging_tab(&self) -> bool {
        self.drag
            .get()
            .is_some_and(|drag| drag.active && matches!(drag.source, Source::Tab(_)))
    }

    fn redraw_pro_button(&self) {
        if let Some(r) = self.layout.borrow().button(Cmd::OpenPro) {
            self.invalidate_rect(r);
        }
    }

    pub fn cancel_drag(&self) -> bool {
        if self.drag.get().is_none() {
            return false;
        }
        self.end_drag(false);
        self.pressed.set(None);
        unsafe {
            if GetCapture() == self.hwnd {
                ReleaseCapture();
            }
        }
        true
    }

    pub(super) fn end_drag(&self, commit: bool) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        if !drag.active {
            if let Source::Note { row, revision } = drag.source {
                if commit
                    && self
                        .screen
                        .borrow()
                        .pro
                        .as_ref()
                        .is_some_and(|v| v.revision == revision)
                {
                    invoke(self.hwnd, Cmd::Library(LibraryCmd::Note(row)));
                }
            }
            return;
        }
        unsafe {
            KillTimer(self.hwnd, DRAG_SCROLL_TIMER);
            SendMessageW(self.tips, TTM_ACTIVATE, 1, 0);
            SetCursor(LoadCursorW(null_mut(), IDC_ARROW));
        }
        self.redraw_source(drag.source);
        if let Some((window, target)) = drag.target {
            if let Some(dest) = frame_for(window) {
                dest.mark_target(None);
                if commit {
                    match (drag.source, target) {
                        (Source::Tab(editor), _) => queue(
                            self.hwnd,
                            Event::DropTab {
                                editor,
                                window,
                                target,
                            },
                        ),
                        (Source::Note { row, revision }, TabTarget::Book(book)) => queue(
                            self.hwnd,
                            Event::DropNote {
                                row,
                                book,
                                revision,
                            },
                        ),
                        _ => (),
                    }
                }
            }
        }
    }

    fn redraw_source(&self, source: Source) {
        match source {
            Source::Tab(_) => {
                self.titlebar();
                self.redraw_pro_button();
            }
            Source::Note { row, .. } => self.sidebar.as_ref().unwrap().redraw_note(row),
        }
    }

    pub(super) unsafe fn scroll_drag(&self) {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt) != 0 && ScreenToClient(self.hwnd, &mut pt) != 0 {
            self.track_drag(pt, true);
        }
    }

    pub(super) unsafe fn track_drag(&self, pt: POINT, scroll: bool) -> bool {
        // Mouse capture routes even other windows' coordinates to this frame.
        self.drag_over(pt, scroll, |screen| WindowFromPoint(screen))
    }

    unsafe fn drag_over(
        &self,
        mut pt: POINT,
        scroll: bool,
        window_at: impl FnOnce(POINT) -> HWND,
    ) -> bool {
        let Some(mut drag) = self.drag.get() else {
            return false;
        };
        if !drag.active {
            let dpi = self.scale.get().0 as u32;
            if (pt.x - drag.origin.x).abs() < GetSystemMetricsForDpi(SM_CXDRAG, dpi).max(1)
                && (pt.y - drag.origin.y).abs() < GetSystemMetricsForDpi(SM_CYDRAG, dpi).max(1)
            {
                return false;
            }
            drag.active = true;
            self.update_hover(None);
            self.redraw_source(drag.source);
            SendMessageW(self.tips, TTM_ACTIVATE, 0, 0);
            SetTimer(self.hwnd, DRAG_SCROLL_TIMER, 280, None);
        }
        ClientToScreen(self.hwnd, &mut pt);
        let root = GetAncestor(window_at(pt), GA_ROOT);
        let next = frame_for(root)
            .filter(|dest| dest.visible() && IsWindowEnabled(root) != 0 && IsIconic(root) == 0)
            .and_then(|dest| match drag.source {
                Source::Tab(editor) => dest.target_at(pt, editor, scroll),
                Source::Note { row, revision } if root == self.hwnd => {
                    let target = dest.target_at(pt, null_mut(), scroll)?;
                    let TabTarget::Book(book) = target else {
                        return None;
                    };
                    let screen = self.screen.borrow();
                    let view = screen.pro.as_ref()?;
                    view.can_move(row, book, revision).then_some(target)
                }
                _ => None,
            })
            .map(|target| (root, target));
        if drag.target != next {
            if let Some((old, _)) = drag.target {
                if next.is_none_or(|(h, _)| h != old) {
                    if let Some(dest) = frame_for(old) {
                        dest.mark_target(None);
                    }
                }
            }
            if let Some((hwnd, target)) = next {
                if let Some(dest) = frame_for(hwnd) {
                    dest.mark_target(Some(target));
                }
            }
            drag.target = next;
        }
        self.drag.set(Some(drag));
        SetCursor(LoadCursorW(
            null_mut(),
            if next.is_some() { IDC_SIZEALL } else { IDC_NO },
        ));
        true
    }

    unsafe fn target_at(&self, screen: POINT, editor: HWND, scroll: bool) -> Option<TabTarget> {
        let mut pt = screen;
        if ScreenToClient(self.hwnd, &mut pt) == 0 {
            return None;
        }
        let (x, y) = (pt.x, pt.y);
        if scroll {
            self.scroll_at_edge(x, y);
        }
        let layout = self.layout.borrow();
        let display = self.screen.borrow();
        if let Some(sidebar) = &self.sidebar {
            if display.panel {
                return None;
            }
            if layout.panes.book_list.hit(x, y) {
                return Sidebar::row_at(sidebar.books, screen).map(TabTarget::Book);
            }
            // An empty note list is drawn by the frame; its list box is hidden.
            let notes = layout.panes.note_list.hit(x, y)
                || matches!(
                    layout.hit(x, y),
                    Some(Cmd::Show(Menu::Notes | Menu::Books) | Cmd::Library(LibraryCmd::NewNote))
                );
            return notes.then_some(TabTarget::Notes);
        }
        let from = display.tabs.iter().position(|tab| tab.editor == editor);
        let count = display.tabs.len() - usize::from(display.settings_open);
        layout.light_target(x, y, from, count)
    }

    unsafe fn scroll_at_edge(&self, x: i32, y: i32) {
        let layout = self.layout.borrow();
        let margin = self.scale.get().px(18);
        if let Some(sidebar) = &self.sidebar {
            let list = layout.panes.book_list;
            if list.hit(x, y) && (y < list.y + margin || y >= list.bottom() - margin) {
                let top = SendMessageW(sidebar.books, LB_GETTOPINDEX, 0, 0);
                let next = if y < list.mid_y() { top - 1 } else { top + 1 };
                SendMessageW(sidebar.books, LB_SETTOPINDEX, next.max(0) as usize, 0);
            }
        } else if layout.title.hit(x, y) {
            let mut tabs = layout.visible_tabs();
            let Some((start, first)) = tabs.next() else {
                return;
            };
            let (end, last) = tabs.next_back().unwrap_or((start, first));
            let next = if x < first.x + margin && start > 0 {
                start - 1
            } else if x >= last.right() - margin
                && x < last.right() + margin
                && end + 1 < self.screen.borrow().tabs.len()
            {
                start + 1
            } else {
                return;
            };
            drop(tabs);
            drop(layout);
            self.screen.borrow_mut().tab_start = Some(next);
            self.reflow();
        }
    }

    fn mark_target(&self, target: Option<TabTarget>) {
        let old = self.tab_target.replace(target);
        if old == target {
            return;
        }
        if !matches!(target, Some(TabTarget::Insert(_))) && self.screen.borrow().tab_start.is_some()
        {
            self.screen.borrow_mut().tab_start = None;
            self.reflow();
        }
        for marker in [old, target].into_iter().flatten() {
            match marker {
                TabTarget::Insert(_) => self.titlebar(),
                TabTarget::OpenPro => self.redraw_pro_button(),
                TabTarget::Book(index) => {
                    if let Some(s) = &self.sidebar {
                        Sidebar::redraw(s.books, index);
                    }
                    self.status();
                }
                TabTarget::Notes => {
                    let layout = self.layout.borrow();
                    self.invalidate_rect(layout.panes.notes);
                    self.invalidate_rect(layout.panes.heading);
                    if let Some(r) = layout.button(Cmd::Library(LibraryCmd::NewNote)) {
                        self.invalidate_rect(r);
                    }
                    self.status();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        notebook::tests::Scratch,
        window::{
            tests::{init_ui, test_window},
            Window,
        },
    };

    impl Frame {
        // A background test process cannot rely on getting the foreground.
        // Hit-test the actual children of the test frame behind the covering
        // application. All other drag and coordinate handling stays native.
        pub(crate) unsafe fn drag_over_covered_window(&self, pt: POINT, dest: HWND, commit: bool) {
            assert!(self.drag.get().unwrap().target.is_none());
            assert!(self.drag_over(pt, false, |mut screen| {
                assert_ne!(ScreenToClient(dest, &mut screen), 0);
                let child = ChildWindowFromPointEx(dest, screen, CWP_SKIPINVISIBLE);
                assert!(!child.is_null());
                child
            }));
            if commit {
                self.end_drag(true);
            }
        }
    }

    fn target(frame: &Frame, x: i32, y: i32, scroll: bool) -> Option<TabTarget> {
        let mut pt = POINT { x, y };
        unsafe {
            assert_ne!(ClientToScreen(frame.hwnd, &mut pt), 0);
            frame.target_at(pt, null_mut(), scroll)
        }
    }

    #[test]
    fn tab_edge_scroll_exposes_hidden_slots_and_resets_without_selecting() {
        let _guard = edit::test_ui();
        let mut w = test_window();
        for _ in 0..20 {
            w.blank().unwrap();
        }
        w.select(0).unwrap();
        let frame = &w.frame;
        let (last, rect) = frame.layout.borrow().visible_tabs().next_back().unwrap();
        let marker = target(frame, rect.right() - 1, rect.mid_y(), true);
        assert_eq!(marker, Some(TabTarget::Insert(last + 2)));
        frame.mark_target(marker);
        assert_eq!(frame.layout.borrow().visible_tabs().next().unwrap().0, 1);
        assert_eq!(w.current(), 0);
        frame.mark_target(None);
        assert_eq!(frame.layout.borrow().visible_tabs().next().unwrap().0, 0);
        assert!(frame.screen.borrow().tab_start.is_none());
    }

    #[test]
    fn pro_targets_respect_native_scroll_empty_lists_and_compact_selectors() {
        let _guard = edit::test_ui();
        init_ui();
        let data = Scratch::new();
        for i in 0..24 {
            std::fs::create_dir_all(data.0.join(format!("Notebooks/노트북 {i:02}"))).unwrap();
        }
        let w = Window::new_pro(Settings::default(), 0, &data.0).unwrap();
        let frame = &w.frame;
        let p = |v| frame.scale.get().px(v);
        unsafe {
            SetWindowPos(
                frame.hwnd,
                null_mut(),
                0,
                0,
                p(1050),
                p(430),
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        let books = frame.layout.borrow().panes.book_list;
        let notes = frame.layout.borrow().panes.note_list;
        assert_eq!(
            target(frame, books.mid_x(), books.y + p(19), false),
            Some(TabTarget::Book(0))
        );
        target(frame, books.mid_x(), books.bottom() - 2, true);
        assert_eq!(
            target(frame, books.mid_x(), books.y + p(19), false),
            Some(TabTarget::Book(1))
        );
        assert_eq!(
            target(frame, notes.mid_x(), notes.mid_y(), false),
            Some(TabTarget::Notes)
        );
        assert_eq!(
            target(frame, books.mid_x(), books.y + 2, true),
            Some(TabTarget::Book(0))
        );
        assert!(!w.has_document());
        frame.screen.borrow_mut().pro.as_mut().unwrap().collapsed = true;
        frame.reflow();
        for menu in [Menu::Books, Menu::Notes] {
            let button = frame.layout.borrow().button(Cmd::Show(menu)).unwrap();
            assert_eq!(
                target(frame, button.mid_x(), button.mid_y(), false),
                Some(TabTarget::Notes)
            );
        }
        w.toggle_panel().unwrap();
        assert_eq!(target(frame, notes.mid_x(), notes.mid_y(), false), None);
        assert!(!w.has_document());
    }
}
