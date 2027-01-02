//! The handful of Rich Edit 4.1 messages that are not projected by windows-sys.
//! Layouts follow richedit.h (four-byte packing, including on x64).
mod columns;
mod lists;
pub use columns::Columns;
mod pictures;
mod style;
use crate::{
    command::Mode,
    document::{wide, MAX_BYTES},
    font::Font,
    markdown::Mark,
};
pub use pictures::Pictures;
use std::{
    io,
    mem::size_of,
    ptr::{null, null_mut},
};
pub use style::Syntax;
use windows_sys::{
    core::w,
    Win32::{
        Foundation::HWND,
        System::LibraryLoader::{GetModuleHandleW, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
        UI::{
            Controls::{
                Dialogs::{FR_DOWN, FR_MATCHCASE},
                *,
            },
            WindowsAndMessaging::*,
        },
    },
};

const PRO_INDENT: &str = "    ";
const EM_EXGETSEL: u32 = 1076;
const EM_EXLIMITTEXT: u32 = 1077;
const EM_EXLINEFROMCHAR: u32 = 1078;
const EM_EXSETSEL: u32 = 1079;
const EM_SETBKGNDCOLOR: u32 = 1091;
const EM_SETCHARFORMAT: u32 = 1092;
const EM_SETEVENTMASK: u32 = 1093;
const EM_SETPARAFORMAT: u32 = 1095;
const EM_SETTARGETDEVICE: u32 = 1096;
const EM_STREAMIN: u32 = 1097;
const EM_SETUNDOLIMIT: u32 = 1106;
const UNDO_LIMIT: usize = 256;
pub const EM_REDO: u32 = 1108;
pub const EM_CANREDO: u32 = 1109;
const EM_STOPGROUPTYPING: u32 = 1112;
const LINE_SPACING: i32 = 26; // twentieths of the text height
pub const EM_PASTESPECIAL: u32 = WM_USER + 64;
const EM_SETTEXTMODE: u32 = 1113;
const EM_GETTEXTEX: u32 = 1118;
const EM_GETTEXTLENGTHEX: u32 = 1119;
const EM_SHOWSCROLLBAR: u32 = WM_USER + 96;
const EM_FINDTEXTEXW: u32 = 1148;
const EM_SETZOOM: u32 = 1249;
pub const EN_SELCHANGE: u32 = 1794;
const ENM_CHANGE: u32 = 1;
const ENM_SCROLL: u32 = 4;
const ENM_SELCHANGE: u32 = 524288;
const TM_PLAINTEXT: usize = 1;
const TM_RICHTEXT: usize = 2;
const TM_MULTILEVELUNDO: usize = 8;
const TM_MULTICODEPAGE: usize = 32;
const SF_TEXT: usize = 1;
const SF_RTF: usize = 2;
const SF_UNICODE: usize = 16;
const CFM_FACE: u32 = 0x20000000;
const CFM_BOLD: u32 = 1;
const CFM_ITALIC: u32 = 2;
const CFM_COLOR: u32 = 0x40000000;
const CFM_SIZE: u32 = 0x80000000;

#[derive(Default)]
#[repr(C)]
struct CharFormat {
    size: u32,
    mask: u32,
    effects: u32,
    height: i32,
    offset: i32,
    foreground: u32,
    charset: u8,
    pitch: u8,
    face: [u16; 32],
}
#[repr(C, packed(4))]
struct GetText {
    size: u32,
    flags: u32,
    codepage: u32,
    default_char: *const u8,
    used_default_char: *mut i32,
}
#[repr(C, packed(4))]
struct Stream {
    cookie: usize,
    error: u32,
    callback: unsafe extern "system" fn(usize, *mut u8, i32, *mut i32) -> u32,
}
#[repr(C)]
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
    pub start: i32,
    pub end: i32,
}

/// The editor reports UTF-16 offsets and display lines (including soft wraps).
/// Use a sparse index to report actual paragraphs and Unicode characters. For
/// large files avoid reading the full buffer on the keystroke path.
#[derive(Default)]
pub struct TextIndex {
    len: i32,
    breaks: Vec<i32>,
    low_surrogates: Vec<i32>,
    valid: bool,
}

impl TextIndex {
    pub fn invalidate(&mut self) {
        self.valid = false;
    }
    pub fn metrics(&mut self, ed: Edit) -> (i32, i32, i32, i32) {
        let len = ed.len();
        let r = ed.selection();
        if len <= 1024 * 1024 && (!self.valid || self.len != len) {
            self.valid = false;
            if let Ok(units) = ed.units(false) {
                self.len = len;
                self.breaks.clear();
                self.low_surrogates.clear();
                for (i, u) in units.into_iter().enumerate() {
                    match u {
                        13 => self.breaks.push(i as i32),
                        0xdc00..=0xdfff => self.low_surrogates.push(i as i32),
                        _ => (),
                    }
                }
                self.valid = true;
            }
        }
        if self.valid && self.len == len {
            let row = self.breaks.partition_point(|&v| v < r.end);
            let start = if row == 0 {
                0
            } else {
                self.breaks[row - 1] + 1
            };
            let chars_before = |idx| idx - self.low_surrogates.partition_point(|&v| v < idx) as i32;
            let end = chars_before(r.end);
            return (
                row as i32 + 1,
                end - chars_before(start) + 1,
                end - chars_before(r.start),
                len - self.low_surrogates.len() as i32,
            );
        }
        let line = if r.end == len {
            ed.send(EM_GETLINECOUNT, 0, 0) - 1
        } else {
            ed.send(EM_EXLINEFROMCHAR, 0, r.end as isize)
        }
        .max(0);
        let start = ed.send(EM_LINEINDEX, line as usize, 0).max(0);
        (
            line as i32 + 1,
            r.end - start as i32 + 1,
            r.end - r.start,
            len,
        )
    }
}
#[repr(C, packed(4))]
struct Find {
    range: Range,
    text: *const u16,
    result: Range,
}

pub fn load_library() -> io::Result<()> {
    // Keep the module loaded for the lifetime of all editing windows.
    if unsafe { LoadLibraryExW(w!("Msftedit.dll"), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) }
        .is_null()
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub struct Edit(pub HWND);

unsafe extern "system" fn read_stream(
    cookie: usize,
    buffer: *mut u8,
    requested: i32,
    written: *mut i32,
) -> u32 {
    let bytes = &mut *(cookie as *mut &[u8]);
    let count = bytes.len().min(requested.max(0) as usize);
    if count > 0 {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, count);
    }
    *bytes = &bytes[count..];
    *written = count as i32;
    0
}

impl Edit {
    pub fn plain(parent: HWND) -> io::Result<Self> {
        Self::create_control(parent, false, TM_PLAINTEXT)
    }
    pub fn create(parent: HWND, preview: bool) -> io::Result<Self> {
        Self::create_control(parent, preview, TM_RICHTEXT)
    }
    fn create_control(parent: HWND, preview: bool, text_mode: usize) -> io::Result<Self> {
        let style = WS_CHILD
            | WS_CLIPSIBLINGS
            | WS_TABSTOP
            | WS_VSCROLL
            | (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN | ES_NOHIDESEL) as u32
            | if preview { 0 } else { WS_HSCROLL };
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                w!("RICHEDIT50W"),
                null(),
                style,
                0,
                0,
                320,
                120,
                parent,
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            )
        };
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        let control = Self(hwnd);
        if preview {
            control.send(EM_SETUNDOLIMIT, 0, 0);
            control.send(EM_SETREADONLY, 1, 0);
        } else {
            if control.send(
                EM_SETTEXTMODE,
                text_mode | TM_MULTILEVELUNDO | TM_MULTICODEPAGE,
                0,
            ) != 0
            {
                control.destroy();
                return Err(io::Error::other(
                    "일반 텍스트 편집기를 초기화할 수 없습니다.",
                ));
            }
            control.send(EM_SETUNDOLIMIT, UNDO_LIMIT, 0);
        }
        // Keep a single logical face when the input language changes. The
        // system still supplies missing glyphs (e.g. Hangul in Consolas).
        const EM_GETLANGOPTIONS: u32 = WM_USER + 121;
        const EM_SETLANGOPTIONS: u32 = WM_USER + 120;
        const IMF_AUTOFONT: isize = 0x2;
        const IMF_AUTOFONTSIZEADJUST: isize = 0x10;
        const IMF_DUALFONT: isize = 0x80;
        let lang = control.send(EM_GETLANGOPTIONS, 0, 0);
        control.send(
            EM_SETLANGOPTIONS,
            0,
            lang & !(IMF_AUTOFONT | IMF_AUTOFONTSIZEADJUST | IMF_DUALFONT),
        );
        control.send(EM_EXLIMITTEXT, 0, MAX_BYTES as isize);
        Ok(control)
    }

    pub fn destroy(self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
    fn send(self, message: u32, w: usize, l: isize) -> isize {
        unsafe { SendMessageW(self.0, message, w, l) }
    }
    fn text_document(self) -> Option<windows::Win32::UI::Controls::RichEdit::ITextDocument> {
        use windows::core::{IUnknown, Interface};
        let mut ole: Option<IUnknown> = None;
        self.send(WM_USER + 60, 0, (&mut ole as *mut _) as isize);
        ole?.cast().ok()
    }
    pub fn command(self, command: u32) -> bool {
        self.send(command, 0, 0) != 0
    }
    pub fn listen(self) {
        self.send(
            EM_SETEVENTMASK,
            0,
            (ENM_CHANGE | ENM_SELCHANGE | ENM_SCROLL) as isize,
        );
    }

    fn stream(self, mut bytes: &[u8], format: usize) -> io::Result<()> {
        let mut stream = Stream {
            cookie: (&mut bytes as *mut &[u8]) as usize,
            error: 0,
            callback: read_stream,
        };
        self.send(EM_STREAMIN, format, (&mut stream as *mut Stream) as isize);
        if stream.error != 0 || !bytes.is_empty() {
            return Err(io::Error::other("문서를 편집기에 불러오지 못했습니다."));
        }
        Ok(())
    }
    pub fn set_source(self, text: &str) -> io::Result<()> {
        if !text.is_empty() {
            let words: Vec<u16> = text.encode_utf16().collect();
            // Stream as plain UTF-16 even when a document starts with an RTF signature.
            let bytes =
                unsafe { std::slice::from_raw_parts(words.as_ptr().cast(), words.len() * 2) };
            self.stream(bytes, SF_TEXT | SF_UNICODE)?;
            if self.len() != words.len() as i32 {
                return Err(io::Error::other(
                    "원본 내용이 잘릴 수 있어 문서를 열지 않았습니다.",
                ));
            }
        }
        self.select(0, 0);
        self.command(EM_EMPTYUNDOBUFFER);
        self.set_modified(false);
        Ok(())
    }
    pub fn set_preview(
        self,
        rtf: &str,
        position: i32,
        font: Font,
        markers: &[(usize, i32, bool)],
        tasks: &mut Vec<(i32, i32, bool)>,
    ) -> io::Result<Vec<u16>> {
        let visible = unsafe { IsWindowVisible(self.0) != 0 };
        if visible {
            self.send(WM_SETREDRAW, 0, 0);
        }
        let result = self.stream(rtf.as_bytes(), SF_RTF).and_then(|_| {
            let units = self.units(false)?;

            tasks.clear();
            let mut iter = markers.iter().copied().peekable();
            let mut start = 0;
            for (i, line) in units.split(|&ch| ch == 13).enumerate() {
                if let Some((_, src, done)) = iter.next_if(|t| t.0 == i) {
                    let mark = crate::markdown::task_marker(done) as u16;
                    if let Some(col) = line.iter().position(|&c| c == mark) {
                        tasks.push(((start + col) as i32, src, done));
                    }
                }
                start += line.len() + 1;
            }

            // The RTF font table already sets ASCII families. For localized
            // family names, apply the UTF-16 face only between task symbols.
            if tasks.is_empty() || !font.name().is_ascii() {
                let cf = CharFormat {
                    size: size_of::<CharFormat>() as u32,
                    mask: CFM_FACE,
                    face: font.face,
                    ..Default::default()
                };
                let apply =
                    |scope| self.send(EM_SETCHARFORMAT, scope, (&cf as *const CharFormat) as isize);
                if tasks.is_empty() {
                    apply(4);
                } else {
                    let mut start = 0;
                    for end in tasks.iter().map(|t| t.0).chain([units.len() as i32]) {
                        if start < end {
                            self.select(start, end);
                            apply(1);
                        }
                        start = end + 1;
                    }
                }
            }
            Ok(units)
        });
        self.select(0, 0);
        if visible {
            self.send(WM_SETREDRAW, 1, 0);
            unsafe {
                windows_sys::Win32::Graphics::Gdi::InvalidateRect(self.0, null(), 1);
            }
        }
        if position > 0 {
            self.scroll_to(position);
        }
        result
    }

    pub fn palette(self, dark: bool, paper: u32, ink: u32, font: Option<Font>) {
        let was_modified = self.modified();
        let theme = if dark {
            w!("DarkMode_Explorer")
        } else {
            w!("Explorer")
        };
        unsafe {
            SetWindowTheme(self.0, theme, null());
        }
        self.send(EM_SETBKGNDCOLOR, 0, paper as isize);
        if let Some(font) = font {
            let _ = self.style(font, ink, ink, None, None, &mut Pictures::default());
            self.set_modified(was_modified);
        }
    }
    #[cfg(test)]
    pub fn font_for_test(self) -> (String, i32, u32) {
        self.test_font(false)
    }
    #[cfg(test)]
    pub fn test_font(self, selection: bool) -> (String, i32, u32) {
        const EM_GETCHARFORMAT: u32 = WM_USER + 58;
        let mut cf = CharFormat {
            size: size_of::<CharFormat>() as u32,
            ..Default::default()
        };
        self.send(
            EM_GETCHARFORMAT,
            usize::from(selection),
            (&mut cf as *mut CharFormat) as isize,
        );
        let end = cf
            .face
            .iter()
            .position(|v| *v == 0)
            .unwrap_or(cf.face.len());
        (
            String::from_utf16_lossy(&cf.face[..end]),
            cf.height,
            cf.effects & (CFM_BOLD | CFM_ITALIC),
        )
    }
    pub fn spacing(self) {
        // Only the line spacing of PARAFORMAT2 is specified. "Multiple", in 1/20 lines.
        #[repr(C)]
        struct Paragraph {
            size: u32,
            mask: u32,
            unused: [u8; 156],
            spacing: i32,
            style: i16,
            rule: u8,
            rest: [u8; 17],
        }
        let fmt = Paragraph {
            size: size_of::<Paragraph>() as u32,
            mask: 0x100,
            unused: [0; 156],
            spacing: LINE_SPACING,
            style: 0,
            rule: 5,
            rest: [0; 17],
        };
        self.send(EM_SETPARAFORMAT, 0, (&fmt as *const Paragraph) as isize);
    }
    pub fn wrap(self, enabled: bool) {
        self.send(EM_SETTARGETDEVICE, 0, (!enabled) as isize);
        self.send(EM_SHOWSCROLLBAR, SB_HORZ as usize, (!enabled) as isize);
    }
    pub fn hide_horizontal_bar(self) {
        // Changing a control's parent or formatting rectangle can restore the
        // previous horizontal scroll range even though word wrapping is on.
        if unsafe { GetWindowLongW(self.0, GWL_STYLE) } as u32 & WS_HSCROLL != 0 {
            self.send(EM_SHOWSCROLLBAR, SB_HORZ as usize, 0);
        }
    }
    pub fn prefix(self) -> String {
        let mut buf = [0u16; 1024];
        let args = GetText {
            size: std::mem::size_of_val(&buf) as u32,
            flags: 0,
            codepage: 1200,
            default_char: null(),
            used_default_char: null_mut(),
        };
        let got = self.send(
            EM_GETTEXTEX,
            (&args as *const GetText) as usize,
            buf.as_mut_ptr() as isize,
        );
        String::from_utf16_lossy(&buf[..got.clamp(0, 1023) as usize])
    }
    pub fn first_line(self) -> String {
        let mut buf = [0u16; 80];
        buf[0] = buf.len() as u16;
        let len = self
            .send(EM_GETLINE, 0, buf.as_mut_ptr() as isize)
            .clamp(0, buf.len() as isize);
        String::from_utf16_lossy(&buf[..len as usize])
            .trim()
            .to_owned()
    }
    // EM_GETSCROLLPOS truncates positions to 16 bits even on 64-bit Windows.
    // Use character offsets and display-line scrolling for long documents.
    pub fn top_character(self) -> i32 {
        let line = self.send(EM_GETFIRSTVISIBLELINE, 0, 0).max(0);
        self.send(EM_LINEINDEX, line as usize, 0).max(0) as i32
    }
    pub fn scroll_to(self, position: i32) {
        if position <= 0 {
            self.send(WM_VSCROLL, SB_TOP as usize, 0);
            return;
        }
        let line = self.send(EM_EXLINEFROMCHAR, 0, position.min(self.len()) as isize);
        let from = self.send(EM_GETFIRSTVISIBLELINE, 0, 0);
        if line >= 0 && line != from {
            self.send(EM_LINESCROLL, 0, line - from);
        }
    }
    pub fn sync_scroll(self, preview: Edit, map: &crate::markdown::ScrollMap) {
        let mut si = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_ALL,
            ..Default::default()
        };
        unsafe {
            GetScrollInfo(self.0, SB_VERT, &mut si);
        }
        if si.nPos > 0 && si.nPos + si.nPage as i32 >= si.nMax {
            preview.send(WM_VSCROLL, SB_BOTTOM as usize, 0);
        } else {
            preview.scroll_to(map.preview_pos(self.top_character()));
        }
    }
    pub fn zoom(self, percent: i32) {
        self.send(EM_SETZOOM, percent as usize, 100);
    }
    pub fn modified(self) -> bool {
        self.command(EM_GETMODIFY)
    }
    pub fn set_modified(self, changed: bool) {
        self.send(EM_SETMODIFY, changed as usize, 0);
    }
    pub fn saved(self) {
        self.command(EM_STOPGROUPTYPING);
        self.set_modified(false);
    }
    pub fn len(self) -> i32 {
        let params = [2u32 | 8, 1200]; // GTL_PRECISE | GTL_NUMCHARS, UTF-16
        self.send(EM_GETTEXTLENGTHEX, params.as_ptr() as usize, 0)
            .max(0) as i32
    }
    pub fn units(self, selected: bool) -> io::Result<Vec<u16>> {
        let len = if selected {
            let r = self.selection();
            r.end - r.start
        } else {
            self.len()
        };
        if len < 0 || len as usize > MAX_BYTES {
            return Err(io::Error::other("문서 크기가 편집 한도를 초과했습니다."));
        }
        let mut buf = vec![0u16; len as usize + 1];
        let args = GetText {
            size: (buf.len() * 2) as u32,
            flags: if selected { 2 } else { 0 },
            codepage: 1200,
            default_char: null(),
            used_default_char: null_mut(),
        };
        let got = self.send(
            EM_GETTEXTEX,
            (&args as *const GetText) as usize,
            buf.as_mut_ptr() as isize,
        );
        if got != len as isize {
            return Err(io::Error::other("편집기에서 전체 문서를 읽지 못했습니다."));
        }
        buf.truncate(len as usize);
        Ok(buf)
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
    fn get_text(self, selected: bool) -> io::Result<String> {
        String::from_utf16(&self.units(selected)?)
            .map_err(|_| io::Error::other("올바르지 않은 유니코드 문자입니다."))
    }
    pub fn text(self) -> io::Result<String> {
        self.get_text(false)
    }
    pub fn selected(self) -> io::Result<String> {
        self.get_text(true)
    }
    pub fn selection(self) -> Range {
        let mut r = Range::default();
        self.send(EM_EXGETSEL, 0, (&mut r as *mut Range) as isize);
        r
    }
    pub fn select(self, start: i32, end: i32) {
        let range = Range { start, end };
        self.send(EM_EXSETSEL, 0, (&range as *const Range) as isize);
    }
    pub fn paste_text(self) {
        // EM_PASTESPECIAL, CF_UNICODETEXT. Never accept embedded objects or RTF in source.
        self.send(EM_PASTESPECIAL, 13, 0);
    }
    pub fn char_at(self, pt: windows_sys::Win32::Foundation::POINT) -> i32 {
        self.send(WM_USER + 39, 0, (&pt as *const _) as isize) as i32
    }
    pub fn point(self, cp: i32) -> windows_sys::Win32::Foundation::POINT {
        let mut pt = windows_sys::Win32::Foundation::POINT::default();
        self.send(WM_USER + 38, (&mut pt as *mut _) as usize, cp as isize);
        pt
    }
    pub fn replace(self, text: &str) {
        self.replace_units(text.encode_utf16().collect());
    }
    fn replace_units(self, mut text: Vec<u16>) {
        text.push(0);
        self.command(EM_STOPGROUPTYPING);
        self.send(EM_REPLACESEL, 1, text.as_ptr() as isize);
        self.command(EM_STOPGROUPTYPING);
    }
    // Rich Edit's display lines include soft wraps. Find actual paragraphs,
    // excluding the next one when the selection ends at its first character.
    fn line_block(self, r: Range, len: i32) -> Range {
        let last = (r.end - 1).max(r.start);
        let end_of_line = [13, 0];
        Range {
            start: self
                .match_range(&end_of_line, r.start, 0, true, true)
                .map_or(0, |v| v.end),
            end: self
                .match_range(&end_of_line, last, -1, false, true)
                .map_or(len, |v| v.start),
        }
    }
    /// Return false to leave ordinary Tab input to Rich Edit.
    pub fn indent_selection(self, mode: Mode, outdent: bool) -> io::Result<bool> {
        let mut selection = self.selection();
        // Select All in rich-text mode can include the implicit final paragraph.
        let len = self.len();
        selection.end = selection.end.min(len);
        if selection.start >= selection.end
            || self
                .match_range(&[13, 0], selection.start, selection.end, false, true)
                .is_none()
        {
            if mode == Mode::Light {
                return Ok(false);
            }
            if !outdent {
                self.replace(PRO_INDENT);
                return Ok(true);
            }
        }
        let indent = match mode {
            Mode::Light => "\t",
            Mode::Pro => PRO_INDENT,
        };
        let block = self.line_block(selection, len);
        let end = block.end.max(selection.end);
        let input = self
            .slice(block.start, end)
            .ok_or_else(|| io::Error::other("선택한 줄을 읽지 못했습니다."))?;
        let mut output = Vec::with_capacity(input.len());
        for line in input.split_inclusive(|&unit| unit == 13) {
            let pos = block.start + output.len() as i32;
            if outdent {
                let remove = if line[0] == 9 {
                    1
                } else {
                    line.iter()
                        .take(PRO_INDENT.len())
                        .take_while(|&&u| u == 32)
                        .count()
                };
                if pos == block.start {
                    selection.start = (selection.start - remove as i32).max(pos);
                }
                selection.end = (selection.end - remove as i32).max(pos);
                output.extend_from_slice(&line[remove..]);
            } else {
                if pos == block.start && selection.start > pos {
                    selection.start += indent.len() as i32;
                }
                selection.end += indent.len() as i32;
                output.extend(indent.encode_utf16());
                output.extend_from_slice(line);
            }
        }
        if output.len() == input.len() {
            return Ok(true);
        }
        if (len - (end - block.start)) as usize + output.len() > MAX_BYTES {
            return Err(io::Error::other(
                "들여쓰기 결과가 문서 크기 한도를 초과합니다.",
            ));
        }
        self.select(block.start, end);
        self.replace_units(output);
        self.select(selection.start, selection.end);
        self.command(EM_SCROLLCARET);
        Ok(true)
    }
    pub fn format(self, mark: Mark) -> io::Result<()> {
        let mut r = self.selection();
        let len = self.len();
        if mark.block() {
            r = self.line_block(r, len);
        } else {
            let marker = match mark {
                Mark::Bold => "**",
                Mark::Strike => "~~",
                Mark::Italic => "*",
                Mark::Code => "\u{60}",
                _ => "",
            };
            let n = marker.len() as i32;
            if n != 0 && r.start >= n && r.end + n <= len {
                let needle = wide(marker);
                let at = |a, b| {
                    self.match_range(&needle, a, b, false, true) == Some(Range { start: a, end: b })
                };
                let both = at(r.start - n, r.start) && at(r.end, r.end + n);
                let inside_bold = mark == Mark::Italic
                    && r.start >= 2
                    && r.end + 2 <= len
                    && at(r.start - 2, r.start - 1)
                    && at(r.end + 1, r.end + 2);
                if both && !inside_bold {
                    r.start -= n;
                    r.end += n;
                }
            }
        }
        self.select(r.start, r.end);
        let (s, a, b) = mark.apply(&self.selected()?);
        if (len - (r.end - r.start)) as usize + s.encode_utf16().count() > MAX_BYTES {
            return Err(io::Error::other("서식 적용 결과가 너무 큽니다."));
        }
        self.replace(&s);
        self.select(r.start + a, r.start + b);
        self.command(EM_SCROLLCARET);
        Ok(())
    }
    fn match_range(
        self,
        query: &[u16],
        from: i32,
        to: i32,
        backwards: bool,
        case: bool,
    ) -> Option<Range> {
        let flags = if backwards { 0 } else { FR_DOWN } | if case { FR_MATCHCASE } else { 0 };
        let mut find = Find {
            range: Range {
                start: from,
                end: to,
            },
            text: query.as_ptr(),
            result: Range::default(),
        };
        let index = self.send(
            EM_FINDTEXTEXW,
            flags as usize,
            (&mut find as *mut Find) as isize,
        );
        (index >= 0 && find.result.end > find.result.start).then_some(find.result)
    }
    pub fn find(self, query: &str, back: bool, case: bool) -> bool {
        if query.is_empty() {
            return false;
        }
        let needle = wide(query);
        let r = self.selection();
        let target = if back {
            self.match_range(&needle, r.start, 0, true, case)
                .or_else(|| self.match_range(&needle, self.len(), 0, true, case))
        } else {
            self.match_range(&needle, r.end, -1, false, case)
                .or_else(|| self.match_range(&needle, 0, -1, false, case))
        };
        if let Some(range) = target {
            if !self.select_exact(range) {
                return false;
            }
            self.command(EM_SCROLLCARET);
            true
        } else {
            false
        }
    }
    pub fn replace_one(self, query: &str, to: &str, case: bool) -> bool {
        if query.is_empty() {
            return false;
        }
        let r = self.selection();
        if r.start < r.end && self.match_range(&wide(query), r.start, r.end, false, case) == Some(r)
        {
            self.replace(to);
            self.find(query, false, case);
            true
        } else {
            self.find(query, false, case)
        }
    }
    pub fn replace_all(self, query: &str, to: &str, case: bool) -> io::Result<usize> {
        if query.is_empty() {
            return Ok(0);
        }
        let needle = wide(query);
        let to: Vec<_> = to.encode_utf16().collect();
        let input = self.units(false)?;
        let mut output = Vec::new();
        let mut start = 0;
        let mut count = 0;
        while let Some(r) = self.match_range(&needle, start, -1, false, case) {
            if r.start < start || r.end as usize > input.len() {
                return Err(io::Error::other("찾기 범위가 잘못되었습니다."));
            }
            output.extend_from_slice(&input[start as usize..r.start as usize]);
            output.extend_from_slice(&to);
            if output.len() > MAX_BYTES {
                return Err(io::Error::other("바꾸기 결과가 너무 큽니다."));
            }
            start = r.end;
            count += 1;
        }
        if count != 0 {
            output.extend_from_slice(&input[start as usize..]);
            if output.len() > MAX_BYTES {
                return Err(io::Error::other("바꾸기 결과가 너무 큽니다."));
            }
            let changed = String::from_utf16(&output)
                .map_err(|_| io::Error::other("변환할 수 없는 문자입니다."))?;
            self.select(0, -1);
            self.replace(&changed);
            self.select(0, 0);
            self.command(EM_SCROLLCARET);
        }
        Ok(count)
    }
}

// The application hosts all Rich Edit controls on one UI thread. Do not
// initialize and tear down copies of that GUI concurrently in the test runner.
#[cfg(test)]
pub fn test_ui() -> std::sync::MutexGuard<'static, ()> {
    static GUI: std::sync::Mutex<()> = std::sync::Mutex::new(());
    GUI.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hidden_control(preview: bool, f: impl FnOnce(Edit)) {
        let _guard = test_ui();
        load_library().unwrap();
        unsafe {
            let parent = CreateWindowExW(
                0,
                w!("STATIC"),
                null(),
                WS_POPUP,
                0,
                0,
                600,
                400,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!parent.is_null());
            let e = Edit::create(parent, preview).unwrap();
            // Rich Edit initializes its interactive selection when its own WS_VISIBLE
            // becomes set. The test's parent remains hidden throughout.
            ShowWindow(e.0, SW_SHOWNA);
            e.palette(false, 0xffffff, 0, (!preview).then(Font::default));
            if !preview {
                e.spacing();
            }
            f(e);
            DestroyWindow(parent);
        }
    }

    #[test]
    fn native_source_keeps_rtf_literal_unicode_and_paragraphs() {
        hidden_control(false, |ed| {
            let s = "{\\rtf1 abc}\r한글💡\r\r끝\r";
            ed.set_source(s).unwrap();
            assert_eq!(ed.text().unwrap(), s);
            assert!(!ed.modified());
            ed.select(12, 16);
            assert_eq!(ed.selected().unwrap(), "한글💡");
            assert_eq!(TextIndex::default().metrics(ed), (2, 4, 3, 19));
            ed.format(Mark::Bold).unwrap();
            assert_eq!(ed.text().unwrap(), "{\\rtf1 abc}\r**한글💡**\r\r끝\r");
            assert!(ed.modified());
            ed.palette(true, 0x202020, 0xfefefe, Some(Font::default()));
            ed.command(EM_UNDO);
            assert_eq!(ed.text().unwrap(), s);
        });
    }
    #[test]
    fn indent_preserves_partial_selection_and_excludes_the_next_line() {
        hidden_control(false, |ed| {
            let text = "위\r가💡나\r둘\r아래";
            ed.set_source(text).unwrap();
            ed.select(3, 9);
            assert_eq!(ed.selected().unwrap(), "💡나\r둘\r");
            assert!(ed.indent_selection(Mode::Light, false).unwrap());
            assert_eq!(ed.text().unwrap(), "위\r\t가💡나\r\t둘\r아래");
            assert_eq!(ed.selected().unwrap(), "💡나\r\t둘\r");
            assert!(ed.indent_selection(Mode::Light, true).unwrap());
            assert_eq!(ed.text().unwrap(), text);
            assert_eq!(ed.selection(), Range { start: 3, end: 9 });
        });
    }

    #[test]
    fn outdent_removes_one_level_and_skips_unindented_lines() {
        hidden_control(false, |ed| {
            ed.set_source("  하나\r\t둘\r셋\r      넷\r").unwrap();
            ed.select(1, ed.len());
            assert!(ed.indent_selection(Mode::Light, true).unwrap());
            assert_eq!(ed.selected().unwrap(), "하나\r둘\r셋\r  넷\r");
            assert!(ed.indent_selection(Mode::Light, true).unwrap());
            assert_eq!(ed.selected().unwrap(), "하나\r둘\r셋\r넷\r");
            ed.saved();
            assert!(ed.indent_selection(Mode::Light, true).unwrap());
            assert!(!ed.modified());
            ed.command(EM_UNDO);
            assert_eq!(ed.text().unwrap(), "하나\r둘\r셋\r  넷\r");
        });
    }

    #[test]
    fn trailing_blank_line_and_toggle_markers() {
        hidden_control(false, |ed| {
            ed.set_source("first\r가💡\r").unwrap();
            ed.select(10, 10);
            assert_eq!(TextIndex::default().metrics(ed), (3, 1, 0, 9));
            ed.format(Mark::Bullet).unwrap();
            assert_eq!(ed.text().unwrap(), "first\r가💡\r- ");
            ed.select(6, 9);
            ed.format(Mark::Bold).unwrap();
            assert_eq!(ed.text().unwrap(), "first\r**가💡**\r- ");
            ed.format(Mark::Bold).unwrap();
            assert_eq!(ed.text().unwrap(), "first\r가💡\r- ");
            ed.select(6, 10);
            ed.format(Mark::Heading(2)).unwrap();
            assert_eq!(ed.text().unwrap(), "first\r## 가💡\r- ");
        });
    }
    #[test]
    fn find_wrap_replace_all_undo() {
        hidden_control(false, |ed| {
            ed.set_source("ab AB\r💡ab").unwrap();
            assert!(ed.find("ab", true, false));
            assert_eq!(ed.selection(), Range { start: 8, end: 10 });
            assert!(ed.find("ab", false, true));
            assert_eq!(ed.selection(), Range { start: 0, end: 2 });
            assert_eq!(ed.replace_all("ab", "가", false).unwrap(), 3);
            assert_eq!(ed.text().unwrap(), "가 가\r💡가");
            ed.command(EM_UNDO);
            assert_eq!(ed.text().unwrap(), "ab AB\r💡ab");
        });
    }
    #[test]
    fn task_symbols_keep_their_face_and_align_labels() {
        hidden_control(true, |ed| {
            unsafe {
                MoveWindow(ed.0, 0, 0, 500, 240, 1);
            }
            // Rich Edit uses the localized family name reported by Windows.
            let installed = crate::font::installed();
            let proportional = installed
                .iter()
                .find(|name| matches!(name.as_str(), "맑은 고딕" | "Malgun Gothic"))
                .map_or("Segoe UI", String::as_str);
            for face in ["Consolas", proportional] {
                let font = Font {
                    face: crate::font::family(face).unwrap(),
                    ..Font::default()
                };
                let doc = crate::markdown::render_with_font(
                    "- [ ] 자료\r- [x] 완료",
                    false,
                    5000,
                    font,
                    crate::accent::colors(false),
                );
                let mut tasks = Vec::new();
                ed.set_preview(&doc.rtf, 0, font, &doc.tasks, &mut tasks)
                    .unwrap();
                assert_eq!(ed.text().unwrap(), "\u{e739}\t자료\r\u{e73d}\t완료");
                assert_eq!(tasks.len(), 2);
                assert_eq!(ed.point(2).x, ed.point(7).x);
                for (pos, _, _) in tasks {
                    ed.select(pos, pos + 1);
                    assert_eq!(ed.test_font(true).0, "Segoe Fluent Icons");
                    ed.select(pos + 2, pos + 3);
                    assert_eq!(ed.test_font(true).0, face);
                }
            }
        });
    }
    #[test]
    fn native_rtf_renders_hangul() {
        hidden_control(true, |ed| {
            let rtf =
                crate::markdown::render("# NoteXX 💡\r\r**진하게**\r\r- [x] 완료", true, 4200);
            ed.set_preview(&rtf.rtf, 0, Font::default(), &rtf.tasks, &mut Vec::new())
                .unwrap();
            let text = ed.text().unwrap();
            assert!(text.starts_with("NoteXX 💡"), "{text:?}");
            assert!(text.contains("진하게"));
            assert!(text.contains('\u{e73d}'));
            assert!(text.contains("완료"));
            assert!(!text.contains("**"));
        });
    }
}
