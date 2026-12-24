//! Compose the entire client area before exposing a new divider position.
//! The frame and its child HWNDs otherwise finish painting at different times.
use super::*;

// Rich Edit can update its scrollbar on screen even when it is asked to
// print into a memory DC. A disabled sibling above the native controls
// clips those writes without taking focus or changing the selection.
pub(super) unsafe fn create_cover(owner: HWND) -> HWND {
    let cover = CreateWindowExW(
        0,
        w!("STATIC"),
        null(),
        WS_CHILD | WS_DISABLED | WS_CLIPSIBLINGS,
        0,
        0,
        0,
        0,
        owner,
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    );
    if !cover.is_null() && SetWindowSubclass(cover, Some(cover_proc), 1, owner as usize) == 0 {
        DestroyWindow(cover);
        return null_mut();
    }
    cover
}

unsafe extern "system" fn cover_proc(
    hwnd: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    id: usize,
    owner: usize,
) -> isize {
    match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            ValidateRect(hwnd, null());
            let frame = FRAMES.with(|map| map.borrow().get(&(owner as HWND)).cloned());
            if let Some(frame) = frame {
                if frame.live_resize.get() && !frame.present_resize() {
                    frame.restore_children();
                }
            }
            return 0;
        }
        WM_NCDESTROY => {
            RemoveWindowSubclass(hwnd, Some(cover_proc), id);
        }
        _ => (),
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

impl Frame {
    pub(super) unsafe fn hide_resize_cover(&self) {
        if !self.resize_cover.is_null() {
            // Leave the last complete frame intact when handing painting
            // back to the native controls at the same coordinates.
            SetWindowPos(
                self.resize_cover,
                null_mut(),
                0,
                0,
                0,
                0,
                SWP_HIDEWINDOW
                    | SWP_NOREDRAW
                    | SWP_NOACTIVATE
                    | SWP_NOZORDER
                    | SWP_NOSIZE
                    | SWP_NOMOVE,
            );
        }
    }

    pub(super) unsafe fn restore_children(&self) {
        self.hide_resize_cover();
        RedrawWindow(
            self.hwnd,
            null(),
            null_mut(),
            RDW_INVALIDATE | RDW_FRAME | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW,
        );
    }

    pub(super) unsafe fn present_resize(&self) -> bool {
        if IsWindowVisible(self.resize_cover) == 0 {
            return false;
        }
        let dest = GetDC(self.resize_cover);
        if dest.is_null() {
            return false;
        }
        let area = self.layout.borrow().area;
        let mut dc = null_mut();
        let buffer = BeginBufferedPaint(dest, &area.raw(), BPBF_COMPATIBLEBITMAP, null(), &mut dc);
        let mut presented = false;
        if buffer != 0 {
            let complete = self.draw_resize(dc, area);
            presented = EndBufferedPaint(buffer, i32::from(complete)) >= 0 && complete;
        }
        ReleaseDC(self.resize_cover, dest);
        if presented {
            // A parent validation can skip children obscured by the cover.
            // Validate each painted HWND explicitly, including the nested
            // Light editor, so no stale erase runs when the cover is hidden.
            ValidateRect(self.hwnd, null());
            ValidateRect(self.resize_cover, null());
            if self.editor_host.get() != self.editor.get() && !self.editor.get().is_null() {
                ValidateRect(self.editor.get(), null());
            }
        }
        presented
    }

    unsafe fn draw_resize(&self, dc: HDC, area: Rect) -> bool {
        let saved = SaveDC(dc);
        if saved == 0 {
            return false;
        }
        self.with_paint_state(|ui| {
            let border = if ui.maximized { 0 } else { self.border_width() };
            paint::scene(dc, ui, false, border, 0, area.h);
        });
        RestoreDC(dc, saved);

        // Back to front, so the search card, its fields and inline rename
        // cover the same parts of the editor and lists as in native painting.
        let first = GetWindow(self.hwnd, GW_CHILD);
        if first.is_null() {
            return true;
        }
        let mut child = GetWindow(first, GW_HWNDLAST);
        while !child.is_null() {
            if child != self.resize_cover
                && IsWindowVisible(child) != 0
                && !self.draw_child(dc, child)
            {
                return false;
            }
            child = GetWindow(child, GW_HWNDPREV);
        }
        true
    }

    unsafe fn draw_child(&self, dc: HDC, child: HWND) -> bool {
        let mut r = RECT::default();
        if GetWindowRect(child, &mut r) == 0 {
            return false;
        }
        MapWindowPoints(null_mut(), self.hwnd, (&mut r as *mut RECT).cast(), 2);
        let saved = SaveDC(dc);
        if saved == 0 {
            return false;
        }
        IntersectClipRect(dc, r.left, r.top, r.right, r.bottom);
        if child == self.overlay {
            self.with_paint_state(|ui| paint::scene(dc, ui, true, 0, r.top, r.bottom));
        } else {
            SetViewportOrgEx(dc, r.left, r.top, null_mut());
            SendMessageW(
                child,
                WM_PRINT,
                dc as usize,
                (PRF_CHILDREN | PRF_CLIENT | PRF_NONCLIENT | PRF_ERASEBKGND) as isize,
            );
            // These decorations normally run in the WM_PAINT subclasses.
            if self.is_field(child) && self.screen.borrow().dark && GetWindowTextLengthW(child) == 0
            {
                draw_field_cue(self, child, dc);
            } else if child == self.editor.get() {
                if let Ok(mut columns) = self.columns.try_borrow_mut() {
                    if columns.count() != 0 {
                        let d = self.screen.borrow();
                        columns.paint_rows(Edit(child), dc, d.dark, d.current_view().font);
                    }
                }
            }
        }
        ValidateRect(child, null());
        RestoreDC(dc, saved) != 0
    }
}
