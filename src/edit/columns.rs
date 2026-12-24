//! Rectangular selections in the Pro source editor. Rich Edit owns the active
//! range. Keep the other rows in document order, in the same UTF-16 coordinates.
mod clipboard;

use super::*;
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::*,
    UI::{Input::KeyboardAndMouse::*, Shell::DefSubclassProc},
};

#[derive(Default)]
pub struct Columns {
    rows: Vec<Range>,
    upward: bool,
    leftward: bool,
    drag: Option<(i32, i32)>,
    // Preserve the desired horizontal positions across short lines.
    edges: Option<(i32, i32)>,
    high_surrogate: Option<u16>,
}

impl Edit {
    fn line(self, cp: i32) -> i32 {
        self.send(EM_EXLINEFROMCHAR, 0, cp as isize).max(0) as i32
    }

    fn line_start(self, line: i32) -> i32 {
        self.send(EM_LINEINDEX, line as usize, 0) as i32
    }

    fn line_range(self, line: i32) -> Range {
        let start = self.line_start(line);
        let end = start + self.send(EM_LINELENGTH, start as usize, 0) as i32;
        Range { start, end }
    }

    fn row(self, line: i32, x: i32, other: i32) -> Range {
        let bounds = self.line_range(line);
        let y = self.point(bounds.start).y + 1;
        let hit = |x| self.char_at(POINT { x, y }).clamp(bounds.start, bounds.end);
        let (a, b) = (hit(x), hit(other));
        Range {
            start: a.min(b),
            end: a.max(b),
        }
    }

    fn slice(self, start: i32, end: i32) -> Option<Vec<u16>> {
        const EM_GETTEXTRANGE: u32 = WM_USER + 75;
        #[repr(C)]
        struct TextRange {
            range: Range,
            buf: *mut u16,
        }
        if start < 0 || end < start || end > self.len() {
            return None;
        }
        if start == end {
            return Some(Vec::new());
        }
        let mut buf = vec![0; (end - start) as usize + 1];
        let mut request = TextRange {
            range: Range { start, end },
            buf: buf.as_mut_ptr(),
        };
        let got = self.send(EM_GETTEXTRANGE, 0, (&mut request as *mut _) as isize);
        buf.pop();
        (got == (end - start) as isize).then_some(buf)
    }

    // Stay inside the display line, including at paragraph breaks, and
    // never split a UTF-16 surrogate pair when moving or deleting.
    fn step(self, cp: i32, left: bool) -> i32 {
        let line = self.line_range(self.line(cp));
        let next = if left { cp - 1 } else { cp + 1 };
        if next < line.start || next > line.end {
            return cp;
        }
        let unit = self
            .slice(next.min(cp), next.max(cp))
            .and_then(|s| s.first().copied());
        match (left, unit) {
            // Rich Edit rounds the start of a range back to the high surrogate.
            (true, Some(0xd800..=0xdfff)) => (next - 1).max(line.start),
            (false, Some(0xd800..=0xdbff)) => (next + 1).min(line.end),
            _ => next,
        }
    }
}

impl Columns {
    pub fn count(&self) -> usize {
        self.rows.len()
    }

    fn primary(&self) -> Range {
        if self.upward {
            self.rows[0]
        } else {
            self.rows[self.rows.len() - 1]
        }
    }

    pub fn selected(&self) -> bool {
        self.rows.iter().any(|r| r.start != r.end)
    }

    fn show(&self, ed: Edit) {
        let r = self.primary();
        ed.select(r.start, r.end);
        ed.command(EM_SCROLLCARET);
        unsafe {
            InvalidateRect(ed.0, null(), 0);
        }
    }

    pub fn clear(&mut self, ed: Edit) {
        if self.rows.is_empty() {
            return;
        }
        let dragging = self.drag.is_some();
        *self = Self::default();
        unsafe {
            if dragging && GetCapture() == ed.0 {
                ReleaseCapture();
            }
            InvalidateRect(ed.0, null(), 0);
        }
    }

    pub fn escape(&mut self, ed: Edit) {
        if self.rows.is_empty() {
            return;
        }
        let r = self.primary();
        let cp = if self.leftward { r.start } else { r.end };
        self.clear(ed);
        ed.select(cp, cp);
    }

    fn rectangle(&mut self, ed: Edit, line: i32, x: i32) {
        let Some((first, anchor)) = self.drag else {
            return;
        };
        self.upward = line < first;
        self.leftward = x < anchor;
        self.edges = Some((anchor.min(x), anchor.max(x)));
        self.rows.clear();
        self.rows
            .extend((first.min(line)..=first.max(line)).map(|i| ed.row(i, anchor, x)));
        self.show(ed);
    }

    fn vertical(&mut self, ed: Edit, up: bool) {
        if self.rows.is_empty() {
            let r = ed.selection();
            if ed.line(r.start) != ed.line(r.end) {
                return;
            }
            self.rows.push(r);
        }
        if self.rows.len() > 1 && self.upward != up {
            if self.upward {
                self.rows.remove(0);
            } else {
                self.rows.pop();
            }
        } else {
            let r = self.primary();
            let line = ed.line(r.start) + if up { -1 } else { 1 };
            if line >= 0 && line < ed.send(EM_GETLINECOUNT, 0, 0) as i32 {
                let (x, other) = *self
                    .edges
                    .get_or_insert_with(|| (ed.point(r.start).x, ed.point(r.end).x));
                let row = ed.row(line, x, other);
                self.upward = up;
                if up {
                    self.rows.insert(0, row);
                } else {
                    self.rows.push(row);
                }
            }
        }
        self.show(ed);
        if self.rows.len() == 1 {
            self.clear(ed);
        }
    }

    fn horizontal(&mut self, ed: Edit, left: bool, extend: bool) {
        if self.rows.is_empty() {
            let r = ed.selection();
            if ed.line(r.start) != ed.line(r.end) {
                return;
            }
            self.rows.push(r);
        }
        let mut direction = self.leftward;
        for r in &mut self.rows {
            let (anchor, active) = if self.leftward {
                (r.end, r.start)
            } else {
                (r.start, r.end)
            };
            let next = if !extend && r.start != r.end {
                if left {
                    r.start
                } else {
                    r.end
                }
            } else {
                ed.step(active, left)
            };
            let anchor = if extend { anchor } else { next };
            if next != anchor {
                direction = next < anchor;
            }
            *r = Range {
                start: anchor.min(next),
                end: anchor.max(next),
            };
        }
        self.leftward = direction;
        self.edges = None;
        self.show(ed);
    }

    fn copy_text(&self, ed: Edit) -> Option<String> {
        let start = self.rows.first()?.start;
        let units = ed.slice(start, self.rows.last()?.end)?;
        self.rows
            .iter()
            .map(|r| {
                String::from_utf16(&units[(r.start - start) as usize..(r.end - start) as usize])
                    .ok()
            })
            .collect::<Option<Vec<_>>>()
            .map(|lines| lines.join("\r\n"))
    }

    fn delete(&mut self, ed: Edit, left: bool) -> bool {
        let mut rows = self.rows.clone();
        if !self.selected() {
            for r in &mut rows {
                if left {
                    r.start = ed.step(r.start, true);
                } else {
                    r.end = ed.step(r.end, false);
                }
            }
        }
        self.replace(ed, &rows, "")
    }

    fn type_text(&mut self, ed: Edit, text: &str) -> bool {
        self.replace(ed, &self.rows.clone(), text)
    }

    // Use one undoable replacement from the first edit through the last.
    // Preserve the gaps verbatim, including line breaks and unselected text.
    fn replace(&mut self, ed: Edit, rows: &[Range], text: &str) -> bool {
        let start = rows[0].start;
        let end = rows[rows.len() - 1].end;
        let Some(input) = ed.slice(start, end) else {
            return false;
        };
        let limit = MAX_BYTES - (ed.len() - (end - start)) as usize;
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        let distribute = text != "\r" && text.split('\r').count() == rows.len();
        let mut parts = text.split('\r');
        let mut output = Vec::new();
        let mut carets = Vec::with_capacity(rows.len());
        let mut prev = start;
        for row in rows {
            if row.start < prev || row.end > end {
                return false;
            }
            output.extend_from_slice(&input[(prev - start) as usize..(row.start - start) as usize]);
            let insert = if distribute {
                parts.next().unwrap()
            } else {
                &text
            };
            output.extend(insert.encode_utf16());
            if output.len() > limit {
                return false;
            }
            let pos = start + output.len() as i32;
            carets.push(Range {
                start: pos,
                end: pos,
            });
            prev = row.end;
        }
        if output != input {
            let Ok(value) = String::from_utf16(&output) else {
                return false;
            };
            ed.select(start, end);
            ed.replace(&value);
        }
        self.rows = carets;
        self.edges = None;
        self.leftward = false;
        self.show(ed);
        true
    }

    // Paint only the region Rich Edit has just redrawn so partial invalidations
    // never toggle an existing highlight a second time.
    pub unsafe fn paint(&self, ed: Edit, wp: usize, lp: isize, dark: bool) {
        let region = CreateRectRgn(0, 0, 0, 0);
        GetUpdateRgn(ed.0, region, 0);
        DefSubclassProc(ed.0, WM_PAINT, wp, lp);
        let dc = GetDC(ed.0);
        SelectClipRgn(dc, region);
        DeleteObject(region);
        // XOR the paper toward the native blue selection tint without
        // replacing the text or its Markdown formatting.
        let brush = CreateSolidBrush(if dark { 0x00904408 } else { 0x00113564 });
        let old = SelectObject(dc, brush);
        let mut rect = RECT::default();
        ed.send(EM_GETRECT, 0, (&mut rect as *mut _) as isize);
        IntersectClipRect(dc, rect.left, rect.top, rect.right, rect.bottom);
        let primary = self.primary();
        let first = ed.top_character();
        for &r in &self.rows {
            if r == primary || r.end < first {
                continue;
            }
            let a = ed.point(r.start);
            if a.y > rect.bottom {
                break;
            }
            let b = ed.point(r.end);
            let line = ed.line(r.start);
            let next = ed.line_start(line + 1);
            let height = if next >= 0 {
                ed.point(next).y - a.y
            } else if line > 0 {
                a.y - ed.point(ed.line_start(line - 1)).y
            } else {
                18
            };
            if r.start == r.end {
                let caret = RECT {
                    left: a.x,
                    top: a.y,
                    right: a.x + 2,
                    bottom: a.y + height,
                };
                InvertRect(dc, &caret);
            } else {
                let right = if b.y == a.y { b.x } else { rect.right };
                PatBlt(
                    dc,
                    a.x.min(right),
                    a.y,
                    (right - a.x).abs(),
                    height,
                    PATINVERT,
                );
            }
        }
        SelectObject(dc, old);
        DeleteObject(brush);
        ReleaseDC(ed.0, dc);
    }

    pub unsafe fn message(&mut self, ed: Edit, msg: u32, wp: usize, lp: isize) -> Option<bool> {
        let down = |key: u16| GetKeyState(key as i32) < 0;
        let point = POINT {
            x: lp as i16 as i32,
            y: (lp >> 16) as i16 as i32,
        };
        match msg {
            WM_LBUTTONDOWN if down(VK_MENU) => {
                SetFocus(ed.0);
                SetCapture(ed.0);
                let line = ed.line(ed.char_at(point));
                self.drag = Some((line, point.x));
                self.rectangle(ed, line, point.x);
                return Some(true);
            }
            WM_MOUSEMOVE | WM_LBUTTONUP if self.drag.is_some() => {
                let line = ed.line(ed.char_at(point).clamp(0, ed.len()));
                self.rectangle(ed, line, point.x);
                if msg == WM_LBUTTONUP {
                    self.drag = None;
                    ReleaseCapture();
                    if self.rows.len() == 1 {
                        self.clear(ed);
                    }
                }
                return Some(true);
            }
            WM_CAPTURECHANGED => self.drag = None,
            WM_KEYDOWN | WM_SYSKEYDOWN if down(VK_CONTROL) && down(VK_MENU) => {
                match wp as u16 {
                    VK_UP | VK_DOWN => self.vertical(ed, wp as u16 == VK_UP),
                    VK_LEFT | VK_RIGHT if down(VK_SHIFT) => {
                        self.horizontal(ed, wp as u16 == VK_LEFT, true)
                    }
                    _ => return None,
                }
                return Some(true);
            }
            _ => (),
        }
        if self.rows.is_empty() {
            return None;
        }
        let success = match msg {
            WM_RBUTTONUP => {
                DefWindowProcW(ed.0, msg, wp, lp);
                true
            }
            WM_RBUTTONDOWN => {
                let cp = ed.char_at(point);
                if !self.rows.iter().any(|r| (r.start..=r.end).contains(&cp)) {
                    self.clear(ed);
                    return None;
                }
                // Rich Edit only knows the primary range. A right click on
                // any other highlighted row must keep the whole selection.
                true
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_UNDO | EM_UNDO | EM_REDO | WM_SETTEXT
            | EM_REPLACESEL | EM_SETSEL => {
                self.clear(ed);
                return None;
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => match wp as u16 {
                VK_ESCAPE => {
                    self.escape(ed);
                    true
                }
                VK_DELETE if !down(VK_SHIFT) => self.delete(ed, false),
                VK_LEFT | VK_RIGHT if !down(VK_CONTROL) => {
                    self.horizontal(ed, wp as u16 == VK_LEFT, down(VK_SHIFT));
                    true
                }
                VK_BACK | VK_RETURN | VK_TAB => true, // handled by WM_CHAR
                VK_UP | VK_DOWN | VK_HOME | VK_END | VK_PRIOR | VK_NEXT | VK_LEFT | VK_RIGHT => {
                    self.clear(ed);
                    return None;
                }
                _ => return None,
            },
            WM_COPY | WM_CUT => {
                !self.selected()
                    || (self
                        .copy_text(ed)
                        .is_some_and(|s| clipboard::write(ed.0, &s))
                        && (msg == WM_COPY || self.delete(ed, false)))
            }
            EM_PASTESPECIAL => clipboard::read(ed.0).is_some_and(|s| self.type_text(ed, &s)),
            WM_CLEAR => !self.selected() || self.delete(ed, false),
            WM_CHAR | WM_IME_CHAR => match wp as u16 {
                8 | 127 => self.delete(ed, true),
                0xd800..=0xdbff => {
                    self.high_surrogate = Some(wp as u16);
                    true
                }
                u @ 0xdc00..=0xdfff => self
                    .high_surrogate
                    .take()
                    .and_then(|h| String::from_utf16(&[h, u]).ok())
                    .is_some_and(|s| self.type_text(ed, &s)),
                u @ (9 | 13 | 32..=0xffff) => {
                    self.high_surrogate = None;
                    self.type_text(ed, &String::from_utf16_lossy(&[u]))
                }
                _ => return None,
            },
            _ => return None,
        };
        Some(success)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        command::{Cmd, View},
        window::tests::{test_pro, test_window},
    };

    // Change only this test thread's keyboard state, never the system input queue.
    fn chord(ed: Edit, modifiers: &[u16], msg: u32, wp: usize, lp: isize) {
        unsafe {
            let mut saved = [0u8; 256];
            assert_ne!(GetKeyboardState(saved.as_mut_ptr()), 0);
            let mut keys = [0u8; 256];
            for &key in modifiers {
                keys[key as usize] = 0x80;
            }
            assert_ne!(SetKeyboardState(keys.as_ptr()), 0);
            ed.send(msg, wp, lp);
            assert_ne!(SetKeyboardState(saved.as_ptr()), 0);
        }
    }

    fn extend(ed: Edit, key: u16) {
        chord(
            ed,
            &[VK_CONTROL, VK_MENU, VK_SHIFT],
            WM_KEYDOWN,
            key as usize,
            1,
        );
    }

    fn drag(ed: Edit, from: i32, to: i32) {
        let coords = |cp| {
            let pt = ed.point(cp);
            ((pt.y + 3) << 16 | pt.x) as isize
        };
        chord(ed, &[VK_SHIFT, VK_MENU], WM_LBUTTONDOWN, 1, coords(from));
        ed.send(WM_MOUSEMOVE, 1, coords(to));
        ed.send(WM_LBUTTONUP, 0, coords(to));
    }

    #[test]
    fn columns_drag_in_reverse_types_on_every_line_and_undoes_together() {
        let _guard = test_ui();
        let (_data, mut w) = test_pro();
        let ed = w.source();
        let original = "abcdef\rghijkl\rmnopqr";
        ed.replace(original);
        drag(ed, 17, 1);
        assert_eq!(w.frame.columns.borrow().count(), 3);
        assert_eq!(
            w.frame.columns.borrow().copy_text(ed).unwrap(),
            "bc\r\nhi\r\nno"
        );
        ed.send(WM_CHAR, '한' as usize, 1);
        assert_eq!(ed.text().unwrap(), "a한def\rg한jkl\rm한pqr");
        assert_eq!(w.frame.columns.borrow().count(), 3);
        w.edit_command(Cmd::Undo).unwrap();
        assert_eq!(ed.text().unwrap(), original);
        assert_eq!(w.frame.columns.borrow().count(), 0);
        w.edit_command(Cmd::Redo).unwrap();
        assert_eq!(ed.text().unwrap(), "a한def\rg한jkl\rm한pqr");
    }

    #[test]
    fn columns_keyboard_skips_line_breaks_and_preserves_surrogates() {
        let _guard = test_ui();
        let (_data, mut w) = test_pro();
        w.set_view(View::Styled).unwrap();
        let ed = w.source();
        ed.replace("ab\r\rcd");
        ed.select(1, 1);
        extend(ed, VK_DOWN);
        extend(ed, VK_DOWN);
        assert_eq!(w.frame.columns.borrow().count(), 3);
        extend(ed, VK_RIGHT);
        assert_eq!(
            w.frame.columns.borrow().copy_text(ed).unwrap(),
            "b\r\n\r\nd"
        );
        ed.send(WM_KEYDOWN, VK_DELETE as usize, 1);
        assert_eq!(ed.text().unwrap(), "a\r\rc");
        for ch in "💡".encode_utf16() {
            ed.send(WM_CHAR, ch as usize, 1);
        }
        assert_eq!(ed.text().unwrap(), "a💡\r💡\rc💡");
        w.content_changed(ed.0);
        assert_eq!(w.frame.columns.borrow().count(), 3);
        ed.send(WM_CHAR, 8, 1);
        assert_eq!(ed.text().unwrap(), "a\r\rc");
        ed.send(WM_CHAR, 8, 1);
        assert_eq!(ed.text().unwrap(), "\r\r");
        ed.send(WM_CHAR, 8, 1);
        assert_eq!(ed.text().unwrap(), "\r\r");
        ed.send(WM_KEYDOWN, VK_ESCAPE as usize, 1);
        ed.send(WM_CHAR, 'x' as usize, 1);
        assert_eq!(ed.text().unwrap(), "\r\rx");
    }

    #[test]
    fn columns_paste_distributes_rows_and_external_selection_cancels() {
        let _guard = test_ui();
        let (_data, w) = test_pro();
        let ed = w.source();
        ed.replace("a1\rb2\rc3");
        ed.select(7, 7);
        extend(ed, VK_UP);
        extend(ed, VK_UP);
        assert!(w.frame.columns.borrow_mut().type_text(ed, "첫\r\n둘\r\n셋"));
        assert_eq!(ed.text().unwrap(), "a첫1\rb둘2\rc셋3");
        assert!(w.frame.columns.borrow_mut().type_text(ed, "!"));
        assert_eq!(ed.text().unwrap(), "a첫!1\rb둘!2\rc셋!3");
        ed.select(0, -1);
        assert_eq!(w.frame.columns.borrow().count(), 0);
        ed.send(WM_CHAR, 'a' as usize, 1);
        assert_eq!(ed.text().unwrap(), "a");
    }

    #[test]
    fn columns_are_scoped_to_the_pro_source() {
        let _guard = test_ui();
        let light = test_window();
        let ed = light.source();
        ed.replace("test\rtest");
        ed.select(1, 1);
        extend(ed, VK_DOWN);
        assert_eq!(light.frame.columns.borrow().count(), 0);
        let (_data, mut w) = test_pro();
        w.set_view(View::Split).unwrap();
        let preview = Edit(w.frame.preview.get());
        extend(preview, VK_DOWN);
        assert_eq!(w.frame.columns.borrow().count(), 0);
    }

    #[test]
    fn columns_context_menu_keeps_other_rows_when_last_row_is_short() {
        let _guard = test_ui();
        let (_data, w) = test_pro();
        let ed = w.source();
        ed.replace("abcdef\rghijkl\rm");
        ed.select(2, 4);
        extend(ed, VK_DOWN);
        extend(ed, VK_DOWN);
        let p = ed.point(3);
        let lp = ((p.y + 2) << 16 | p.x) as isize;
        ed.send(WM_RBUTTONDOWN, 2, lp);
        ed.send(WM_RBUTTONUP, 0, lp);
        assert!(crate::frame::has_selection(w.hwnd(), ed));
        assert_eq!(
            w.frame.columns.borrow().copy_text(ed).unwrap(),
            "cd\r\nij\r\n"
        );
        ed.command(WM_CLEAR);
        assert_eq!(ed.text().unwrap(), "abef\rghkl\rm");
    }

    #[test]
    fn columns_zero_width_drag_and_committed_ime_input() {
        let _guard = test_ui();
        let (_data, w) = test_pro();
        let ed = w.source();
        ed.replace("ab\rcd\ref");
        drag(ed, 1, 7);
        ed.send(WM_IME_CHAR, '글' as usize, 1);
        ed.send(WM_CHAR, '!' as usize, 1);
        assert_eq!(ed.text().unwrap(), "a글!b\rc글!d\re글!f");
        w.status();
        assert!(w.frame.screen.borrow().count.contains("3줄"));
        ed.send(WM_LBUTTONDOWN, 1, 0);
        ed.send(WM_LBUTTONUP, 0, 0);
        assert_eq!(w.frame.columns.borrow().count(), 0);
    }

    #[test]
    fn columns_keyboard_retains_the_desired_column_across_short_lines() {
        let _guard = test_ui();
        let (_data, w) = test_pro();
        let ed = w.source();
        ed.replace("abcd\rx\refgh\r");
        ed.select(2, 2);
        for _ in 0..3 {
            chord(ed, &[VK_CONTROL, VK_MENU], WM_KEYDOWN, VK_DOWN as usize, 1);
        }
        assert_eq!(w.frame.columns.borrow().count(), 4);
        ed.send(WM_CHAR, '!' as usize, 1);
        assert_eq!(ed.text().unwrap(), "ab!cd\rx!\ref!gh\r!");
        extend(ed, VK_UP);
        assert_eq!(w.frame.columns.borrow().count(), 3);
        ed.send(WM_CHAR, 'z' as usize, 1);
        assert_eq!(ed.text().unwrap(), "ab!zcd\rx!z\ref!zgh\r!");
    }
}
