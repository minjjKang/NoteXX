//! Rectangular selections in the Pro source editor. Keep the native selection
//! on the active row for commands, but paint all rows together.
mod clipboard;

use super::*;
use windows::{
    core::BSTR,
    Win32::UI::Controls::RichEdit::{tomAllowOffClient, tomClientCoord, tomConstants},
};
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::*,
    UI::{Input::KeyboardAndMouse::*, Shell::DefSubclassProc},
};

const EM_HIDESELECTION: u32 = WM_USER + 63;
// This timer shares the Rich Edit HWND with the control's internal timers.
const BLINK_TIMER: usize = 0x4e585843;

#[derive(Default)]
pub struct Columns {
    rows: Vec<Range>,
    upward: bool,
    leftward: bool,
    drag: Option<(i32, i32)>,
    // Preserve the desired horizontal positions across short lines.
    edges: Option<(i32, i32)>,
    high_surrogate: Option<u16>,
    blink_off: bool,
    caret_rects: Vec<RECT>,
}

impl Edit {
    // Rich Edit can draw a newly selected range synchronously. Keep it frozen
    // until the real primary selection is in place and its native UI hidden.
    fn update_columns(self, primary: Range, change: Option<(Range, &[u16])>) -> bool {
        let Some(doc) = self.text_document() else {
            return false;
        };
        unsafe {
            let frozen = doc.Freeze().is_ok();
            let ok = change.is_none_or(|(r, text)| {
                // A detached TOM range changes the span in one undo step
                // without selecting any of the text between the columns.
                self.command(EM_STOPGROUPTYPING);
                let result = doc
                    .Range(r.start, r.end)
                    .and_then(|span| span.SetText(&BSTR::from_wide(text)));
                self.command(EM_STOPGROUPTYPING);
                result.is_ok()
            });
            if ok {
                self.select(primary.start, primary.end);
                self.send(EM_HIDESELECTION, 1, 0);
            }
            if frozen {
                let _ = doc.Unfreeze();
            }
            ok
        }
    }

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

    fn show(&mut self, ed: Edit) {
        ed.update_columns(self.primary(), None);
        ed.command(EM_SCROLLCARET);
        self.restart_carets(ed);
    }

    fn restart_carets(&mut self, ed: Edit) {
        self.blink_off = false;
        unsafe {
            let interval = GetCaretBlinkTime();
            if GetFocus() == ed.0 && self.drag.is_none() && !matches!(interval, 0 | u32::MAX) {
                SetTimer(ed.0, BLINK_TIMER, interval, None);
            } else {
                KillTimer(ed.0, BLINK_TIMER);
            }
            InvalidateRect(ed.0, null(), 0);
        }
    }

    pub fn clear(&mut self, ed: Edit) {
        if self.rows.is_empty() {
            return;
        }
        let dragging = self.drag.is_some();
        *self = Self::default();
        ed.send(EM_HIDESELECTION, 0, 0);
        unsafe {
            KillTimer(ed.0, BLINK_TIMER);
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
        let primary = if self.upward {
            carets[0]
        } else {
            carets[carets.len() - 1]
        };
        let change = (output != input).then_some((Range { start, end }, output.as_slice()));
        if !ed.update_columns(primary, change) {
            return false;
        }
        self.rows = carets;
        self.edges = None;
        self.leftward = false;
        ed.command(EM_SCROLLCARET);
        self.restart_carets(ed);
        true
    }

    // Render text, highlights and carets into one bitmap. The display never
    // sees a bare text frame between two multi-cursor frames.
    pub unsafe fn paint(&mut self, ed: Edit, dark: bool) {
        let mut ps = PAINTSTRUCT::default();
        let dest = BeginPaint(ed.0, &mut ps);
        let r = ps.rcPaint;
        if !dest.is_null() && r.left < r.right && r.top < r.bottom {
            let mut dc = null_mut();
            let buffer = BeginBufferedPaint(dest, &r, BPBF_COMPATIBLEBITMAP, null(), &mut dc);
            if buffer == 0 {
                dc = dest;
            }
            ed.send(WM_PRINTCLIENT, dc as usize, PRF_CLIENT as isize);
            self.paint_rows(ed, dc, dark);
            if buffer != 0 {
                EndBufferedPaint(buffer, 1);
            }
        }
        EndPaint(ed.0, &ps);
    }

    unsafe fn paint_rows(&mut self, ed: Edit, dc: HDC, dark: bool) {
        let Some(doc) = ed.text_document() else {
            return;
        };
        let mut rect = RECT::default();
        ed.send(EM_GETRECT, 0, (&mut rect as *mut _) as isize);
        let saved = SaveDC(dc);
        IntersectClipRect(dc, rect.left, rect.top, rect.right, rect.bottom);
        let brush = GetStockObject(DC_BRUSH);
        SelectObject(dc, brush);
        let ink = crate::paint::Palette::new(dark).ink;
        let mut width = 1u32;
        SystemParametersInfoW(SPI_GETCARETWIDTH, 0, (&mut width as *mut u32).cast(), 0);
        let focused = GetFocus() == ed.0;
        self.caret_rects.clear();
        let first = ed.top_character();
        let visible = self.rows.partition_point(|r| r.end < first);
        for r in &self.rows[visible..] {
            let a = ed.point(r.start);
            if a.y >= rect.bottom {
                break;
            }
            // Ask for this line's own bottom, even on the last line or
            // immediately below a Markdown heading with a different font.
            let flags = tomConstants(tomClientCoord.0 | tomAllowOffClient.0 | TA_BOTTOM as i32);
            let (mut x, mut bottom) = (0, 0);
            if doc
                .Range(r.start, r.start)
                .and_then(|range| range.GetPoint(flags, &mut x, &mut bottom))
                .is_err()
            {
                continue;
            }
            let height = bottom - a.y;
            if height <= 0 {
                continue;
            }
            let mut active = a.x;
            if r.start != r.end {
                let b = ed.point(r.end);
                let right = if b.y == a.y { b.x } else { rect.right };
                SetDCBrushColor(dc, if dark { 0x00904408 } else { 0x00113564 });
                PatBlt(
                    dc,
                    a.x.min(right),
                    a.y,
                    (right - a.x).abs(),
                    height,
                    PATINVERT,
                );
                if !self.leftward {
                    active = right;
                }
            }
            if focused {
                // Exclude the extra paragraph leading from the insertion bar.
                let h = (height * 20 + LINE_SPACING / 2) / LINE_SPACING;
                let caret = RECT {
                    left: active,
                    top: a.y,
                    right: active + width as i32,
                    bottom: a.y + h,
                };
                self.caret_rects.push(caret);
                if !self.blink_off {
                    SetDCBrushColor(dc, ink);
                    FillRect(dc, &caret, brush);
                }
            }
        }
        RestoreDC(dc, saved);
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
                    } else {
                        self.restart_carets(ed);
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
            WM_TIMER if wp == BLINK_TIMER => {
                if self.drag.is_none() && GetFocus() == ed.0 {
                    self.blink_off = !self.blink_off;
                    for rect in &self.caret_rects {
                        InvalidateRect(ed.0, rect, 0);
                    }
                }
                true
            }
            WM_SETFOCUS | WM_KILLFOCUS | WM_SETREDRAW if msg != WM_SETREDRAW || wp != 0 => {
                DefSubclassProc(ed.0, msg, wp, lp);
                ed.send(EM_HIDESELECTION, 1, 0);
                self.restart_carets(ed);
                true
            }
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
        w.status();
        assert!(w.frame.screen.borrow().count.contains("3줄 세로 선택"));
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
        chord(ed, &[], WM_KEYDOWN, VK_DELETE as usize, 1);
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
        assert!(w.frame.screen.borrow().count.contains("커서 3개"));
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

    #[test]
    fn columns_keep_the_primary_caret_and_change_notifications_during_typing() {
        let _guard = test_ui();
        let (_data, mut w) = test_pro();
        let ed = w.source();
        ed.replace("abcdef\rghijkl\rmnopqr");
        drag(ed, 17, 1);
        ed.set_modified(false);
        while crate::event::pop().is_some() {}
        for (ch, cp) in [('한', 2), ('글', 3)] {
            ed.send(WM_CHAR, ch as usize, 1);
            assert_eq!(ed.selection(), Range { start: cp, end: cp });
            assert!(ed.modified());
            assert!(!w.frame.columns.borrow().selected());
            let mut changed = false;
            while let Some((hwnd, ev)) = crate::event::pop() {
                if let crate::event::Event::Content(child) = ev {
                    changed |= hwnd == w.hwnd() && child == ed.0;
                }
            }
            assert!(changed);
        }
        assert_eq!(ed.text().unwrap(), "a한글def\rg한글jkl\rm한글pqr");
        w.edit_command(Cmd::Undo).unwrap();
        assert_eq!(ed.text().unwrap(), "a한def\rg한jkl\rm한pqr");
    }

    #[test]
    fn columns_paint_all_carets_together_and_clear_the_highlight_on_input() {
        let _guard = test_ui();
        let (_data, w) = test_pro();
        let ed = w.source();
        ed.replace("header\rabcdef\rghijkl\rmnopqr");
        unsafe {
            // A fully transparent window gets real Rich Edit paints and a
            // caret without showing the test document on the desktop.
            let h = w.hwnd();
            SetWindowLongW(
                h,
                GWL_EXSTYLE,
                (WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) as i32,
            );
            SetLayeredWindowAttributes(h, 0, 0, LWA_ALPHA);
            ShowWindow(h, SW_SHOWNOACTIVATE);
            SetFocus(ed.0);
            RedrawWindow(
                h,
                null(),
                null_mut(),
                RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW,
            );
            let pixels = |column| {
                UpdateWindow(ed.0);
                let dc = GetDC(ed.0);
                let colors = [1, 2, 3].map(|line| {
                    let pt = ed.point(ed.line_start(line) + column);
                    GetPixel(dc, pt.x, pt.y + 1)
                });
                ReleaseDC(ed.0, dc);
                colors
            };
            let paper = pixels(2);
            drag(ed, 24, 8);
            assert!(pixels(2).iter().zip(paper).all(|(color, bg)| *color != bg));
            ed.send(WM_CHAR, 'x' as usize, 1);
            assert_eq!(pixels(1), paper);
            let bars = pixels(2);
            assert!(bars
                .iter()
                .all(|color| *color == bars[0] && *color != paper[0]));
            ed.send(WM_TIMER, BLINK_TIMER, 0);
            assert_eq!(pixels(2), paper);
            ed.send(WM_CHAR, 'y' as usize, 1);
            assert_eq!(pixels(2), paper);
            assert_eq!(pixels(3), bars);
            ed.send(WM_TIMER, BLINK_TIMER, 0);
            assert_eq!(pixels(3), paper);
            ed.send(WM_TIMER, BLINK_TIMER, 0);
            assert_eq!(pixels(3), bars);
            ed.send(WM_KEYDOWN, VK_ESCAPE as usize, 1);
            assert_eq!(w.frame.columns.borrow().count(), 0);
        }
    }
}
