//! Inline IMM composition for the Pro multi-cursor editor. Only committed
//! text belongs in the document or the undo history.
use super::*;
use crate::paint::Palette;
use windows_sys::Win32::{Foundation::SIZE, UI::Input::Ime::*};

struct Context(HWND, HIMC);

impl Context {
    fn get(ed: Edit) -> Option<Self> {
        let handle = unsafe { ImmGetContext(ed.0) };
        (!handle.is_null()).then(|| Self(ed.0, handle))
    }

    fn read(&self, kind: IME_COMPOSITION_STRING) -> Option<Vec<u16>> {
        unsafe {
            let len = ImmGetCompositionStringW(self.1, kind, null_mut(), 0);
            if len < 0 || len % 2 != 0 || len as usize > MAX_BYTES {
                return None;
            }
            let mut buf = vec![0u16; len as usize / 2];
            if len > 0
                && ImmGetCompositionStringW(self.1, kind, buf.as_mut_ptr().cast(), len as u32)
                    != len
            {
                return None;
            }
            Some(buf)
        }
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        unsafe {
            ImmReleaseContext(self.0, self.1);
        }
    }
}

impl Edit {
    // ImmNotifyIME may deliver the final composition synchronously. The
    // caller must release the selection borrow first.
    pub fn finish_column_ime(self, commit: bool) {
        if let Some(ctx) = Context::get(self) {
            let action = if commit { CPS_COMPLETE } else { CPS_CANCEL };
            unsafe {
                ImmNotifyIME(ctx.1, NI_COMPOSITIONSTR, action, 0);
            }
        }
    }
}

impl Columns {
    pub fn preediting(&self) -> bool {
        !self.preedit.is_empty()
    }

    pub fn should_finish_ime(&self, msg: u32, wp: usize) -> bool {
        self.preediting()
            && match msg {
                WM_KILLFOCUS | WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_UNDO | EM_UNDO | EM_REDO
                | EM_PASTESPECIAL | WM_CUT | WM_CLEAR | EM_REPLACESEL => true,
                WM_KEYDOWN => matches!(
                    wp as u16,
                    VK_LEFT
                        | VK_RIGHT
                        | VK_UP
                        | VK_DOWN
                        | VK_HOME
                        | VK_END
                        | VK_PRIOR
                        | VK_NEXT
                        | VK_TAB
                        | VK_RETURN
                ),
                _ => false,
            }
    }

    pub(super) fn position_ime(&self, ed: Edit) {
        let Some(ctx) = Context::get(ed) else { return };
        let pt = ed.point(self.primary().start);
        let form = CANDIDATEFORM {
            dwStyle: CFS_CANDIDATEPOS,
            ptCurrentPos: POINT {
                x: pt.x,
                y: pt.y + self.caret_rects.first().map_or(20, |r| r.bottom - r.top),
            },
            ..Default::default()
        };
        unsafe {
            ImmSetCandidateWindow(ctx.1, &form);
        }
    }

    pub(super) fn composition(&mut self, ed: Edit, wp: usize, flags: u32) -> bool {
        let ctx = Context::get(ed);
        let result = if flags & GCS_RESULTSTR != 0 {
            let Some(units) = ctx.as_ref().and_then(|c| c.read(GCS_RESULTSTR)) else {
                return false;
            };
            Some(String::from_utf16_lossy(&units))
        } else {
            None
        };
        let preview = if flags & GCS_COMPSTR != 0 {
            ctx.as_ref()
                .and_then(|c| c.read(GCS_COMPSTR))
                .unwrap_or_default()
        } else if flags & CS_INSERTCHAR != 0 && wp != 0 {
            vec![wp as u16]
        } else if flags == 0 || result.is_some() {
            Vec::new()
        } else {
            return true; // Only the clause, cursor or attributes changed.
        };
        drop(ctx);
        self.apply_ime(ed, result.as_deref(), preview)
    }

    // A Korean IME can finish one syllable and begin the next in one message.
    // Read both before changing the control and move the preview with the carets.
    fn apply_ime(&mut self, ed: Edit, result: Option<&str>, preview: Vec<u16>) -> bool {
        self.preedit = preview;
        if let Some(text) = result.filter(|s| !s.is_empty()) {
            if !self.type_text(ed, text) {
                return false;
            }
            self.position_ime(ed);
        } else {
            self.restart_carets(ed);
        }
        true
    }
}

// Make room for the uncommitted text in the buffered line only. Repainting
// the original document on cancellation restores even nonempty selections.
pub(super) unsafe fn draw(
    dc: HDC,
    text: &[u16],
    row: RECT,
    suffix: i32,
    height: i32,
    font: Font,
    colors: Palette,
) -> i32 {
    let spec = LOGFONTW {
        lfFaceName: font.face,
        lfHeight: height,
        lfWeight: if font.style.bold() { 700 } else { 400 },
        lfItalic: font.style.italic() as u8,
        lfUnderline: 1,
        lfCharSet: DEFAULT_CHARSET,
        lfQuality: CLEARTYPE_QUALITY,
        ..Default::default()
    };
    let face = CreateFontIndirectW(&spec);
    let old = SelectObject(dc, face);
    let mut size = SIZE::default();
    GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut size);
    let end = row.left + size.cx;
    let shift = end - suffix;
    let brush = GetStockObject(DC_BRUSH);
    SetDCBrushColor(dc, colors.paper);
    if shift != 0 {
        let width = row.right - end.max(suffix);
        if width > 0 {
            BitBlt(
                dc,
                end,
                row.top,
                width,
                row.bottom - row.top,
                dc,
                suffix,
                row.top,
                SRCCOPY,
            );
        }
        if shift < 0 {
            FillRect(
                dc,
                &RECT {
                    left: row.right + shift,
                    ..row
                },
                brush,
            );
        }
    }
    FillRect(dc, &RECT { right: end, ..row }, brush);
    SetTextColor(dc, colors.ink);
    SetBkMode(dc, TRANSPARENT as i32);
    TextOutW(dc, row.left, row.top, text.as_ptr(), text.len() as i32);
    SelectObject(dc, old);
    DeleteObject(face);
    end
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::tests::test_pro;

    #[test]
    fn columns_commit_one_syllable_and_preview_the_next_without_extra_undo_steps() {
        let _guard = test_ui();
        let (_data, w) = test_pro();
        let ed = w.source();
        ed.replace("a1\rb2\rc3");
        ed.select(1, 2);
        {
            let mut columns = w.frame.columns.borrow_mut();
            columns.vertical(ed, false);
            columns.vertical(ed, false);
        }
        ed.send(WM_IME_STARTCOMPOSITION, 0, 0);
        ed.send(
            WM_IME_COMPOSITION,
            'ㅎ' as usize,
            (CS_INSERTCHAR | CS_NOMOVECARET) as isize,
        );
        assert_eq!(w.frame.columns.borrow().preedit, ['ㅎ' as u16]);
        assert_eq!(ed.text().unwrap(), "a1\rb2\rc3");
        ed.send(WM_IME_COMPOSITION, 0, 0);
        assert!(!w.frame.columns.borrow().preediting());
        {
            let mut columns = w.frame.columns.borrow_mut();
            for ch in ['ㅎ', '하', '한'] {
                assert!(columns.apply_ime(ed, None, vec![ch as u16]));
                assert_eq!(ed.text().unwrap(), "a1\rb2\rc3");
            }
            assert!(columns.apply_ime(ed, Some("한"), vec!['ㄱ' as u16]));
            assert_eq!(columns.preedit, ['ㄱ' as u16]);
            assert_eq!(ed.text().unwrap(), "a한\rb한\rc한");
            assert!(columns.apply_ime(ed, Some("글"), Vec::new()));
        }
        ed.send(WM_IME_ENDCOMPOSITION, 0, 0);
        assert_eq!(ed.text().unwrap(), "a한글\rb한글\rc한글");
        assert!(ed.command(EM_UNDO));
        assert_eq!(ed.text().unwrap(), "a한\rb한\rc한");
        assert!(ed.command(EM_UNDO));
        assert_eq!(
            w.frame.columns.borrow().copy_text(ed).unwrap(),
            "1\r\n2\r\n3"
        );
        ed.send(WM_CHAR, 'X' as usize, 1);
        assert_eq!(ed.text().unwrap(), "aX\rbX\rcX");
        assert!(!ed.command(EM_CANREDO));
    }

    #[test]
    #[ignore = "Requires the Windows Korean IME and an interactive desktop"]
    fn korean_ime_displays_each_syllable_inline_and_undo_restores_carets() {
        use windows_sys::Win32::System::Ole::{OleInitialize, OleUninitialize};
        let _guard = test_ui();
        unsafe {
            let ole = OleInitialize(null());
            let (_data, w) = test_pro();
            let ed = w.source();
            let h = w.hwnd();
            SetWindowLongW(
                h,
                GWL_EXSTYLE,
                (WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) as i32,
            );
            SetLayeredWindowAttributes(h, 0, 0, LWA_ALPHA);
            ShowWindow(h, SW_SHOWNOACTIVATE);
            SetFocus(ed.0);
            ed.replace("a1\rb2\rc3");
            ed.select(1, 1);
            w.frame.columns.borrow_mut().vertical(ed, false);
            w.frame.columns.borrow_mut().vertical(ed, false);
            ed.send(WM_CHAR, 'X' as usize, 1);
            let ctx = Context::get(ed).unwrap();
            let compose = |ch: char| {
                let unit = ch as u16;
                assert_ne!(
                    ImmSetCompositionStringW(
                        ctx.1,
                        SCS_SETSTR,
                        (&unit as *const u16).cast(),
                        2,
                        null(),
                        0
                    ),
                    0
                );
                let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
                while w.frame.columns.borrow().preedit != [unit] {
                    assert!(
                        std::time::Instant::now() < until,
                        "missing inline composition for {ch}"
                    );
                    let mut msg = MSG::default();
                    if PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    } else {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                }
                UpdateWindow(ed.0);
                let columns = w.frame.columns.borrow();
                assert_eq!(columns.caret_rects.len(), 3);
                for (r, bar) in columns.rows.iter().zip(&columns.caret_rects) {
                    assert!(bar.left > ed.point(r.start).x);
                }
            };
            for ch in ['ㅎ', '하', '한'] {
                compose(ch);
                assert_eq!(ed.text().unwrap(), "aX1\rbX2\rcX3");
            }
            ed.finish_column_ime(true);
            assert_eq!(ed.text().unwrap(), "aX한1\rbX한2\rcX한3");
            compose('ㄱ');
            ed.finish_column_ime(false);
            assert!(!w.frame.columns.borrow().preediting());
            assert_eq!(ed.text().unwrap(), "aX한1\rbX한2\rcX한3");
            compose('글');
            assert!(ed.command(EM_UNDO));
            assert_eq!(ed.text().unwrap(), "aX한1\rbX한2\rcX한3");
            assert_eq!(w.frame.columns.borrow().count(), 3);
            assert!(ed.command(EM_REDO));
            assert_eq!(ed.text().unwrap(), "aX한글1\rbX한글2\rcX한글3");
            compose('끝');
            ed.send(WM_LBUTTONDOWN, 1, 0);
            ed.send(WM_LBUTTONUP, 0, 0);
            assert_eq!(ed.text().unwrap(), "aX한글끝1\rbX한글끝2\rcX한글끝3");
            assert_eq!(w.frame.columns.borrow().count(), 0);
            drop(ctx);
            drop(w);
            if ole >= 0 {
                OleUninitialize();
            }
        }
    }
}
