use super::*;
use pulldown_cmark::{Event, Options, Parser, Tag};
use windows_sys::core::GUID;

// TOM ITextDocument (tom.h). Suspend history only while applying display
// attributes. Clearing the undo buffer would also discard the user's edits.
type Object = *mut *const VTable;
#[repr(C)]
struct VTable {
    query: unsafe extern "system" fn(Object, *const GUID, *mut Object) -> i32,
    add_ref: usize,
    release: unsafe extern "system" fn(Object) -> u32,
    dispatch_and_document: [usize; 19],
    undo: unsafe extern "system" fn(Object, i32, *mut i32) -> i32,
}
struct Pause(Object);
impl Pause {
    fn new(ed: Edit) -> Option<Self> {
        let mut ole: Object = null_mut();
        let mut doc: Object = null_mut();
        let iid = GUID::from_u128(0x8cc497c0_a1df_11ce_8098_00aa0047be5d);
        ed.send(WM_USER + 60, 0, (&mut ole as *mut Object) as isize);
        if ole.is_null() {
            return None;
        }
        unsafe {
            ((**ole).query)(ole, &iid, &mut doc);
            ((**ole).release)(ole);
            if doc.is_null() {
                return None;
            }
            if ((**doc).undo)(doc, -9999995, null_mut()) < 0 {
                ((**doc).release)(doc);
                return None;
            }
        }
        Some(Self(doc))
    }
}
impl Drop for Pause {
    fn drop(&mut self) {
        unsafe {
            ((**self.0).undo)(self.0, -9999994, null_mut());
            ((**self.0).release)(self.0);
        }
    }
}
impl Edit {
    pub fn style(self, font: Font, ink: u32, accent: u32, source: Option<&str>) -> io::Result<()> {
        let mut base = CharFormat {
            size: size_of::<CharFormat>() as u32,
            mask: CFM_COLOR | CFM_SIZE | CFM_FACE | CFM_BOLD | CFM_ITALIC | 4 | 8,
            effects: font.style.bold() as u32 | ((font.style.italic() as u32) << 1),
            height: font.size as i32 * 20,
            face: font.face,
            foreground: ink,
            ..Default::default()
        };
        let set = |scope, cf: &CharFormat| {
            self.send(EM_SETCHARFORMAT, scope, (cf as *const CharFormat) as isize)
        };
        let saved = self.modified();
        let sel = self.selection();
        let top = self.top_character();
        let _pause =
            Pause::new(self).ok_or_else(|| io::Error::other("편집 서식을 적용할 수 없습니다."))?;
        let mask = self.send(EM_SETEVENTMASK, 0, 0);
        let visible = unsafe { IsWindowVisible(self.0) != 0 };
        if visible {
            self.send(WM_SETREDRAW, 0, 0);
        }
        // The palette sets the face on creation and preference changes.
        // Reassigning it on every edit interferes with fallback and IME runs.
        if source.is_some() {
            base.mask &= !CFM_FACE;
        } else {
            set(0, &base);
        }
        set(4, &base);
        let mut insertion = base;
        if let Some(text) = source {
            let input = text.replace('\r', "\n");
            let mut units = vec![0i32; input.len() + 1];
            let mut cp = 0;
            for (i, ch) in input.char_indices() {
                units[i] = cp;
                cp += ch.len_utf16() as i32;
            }
            units[input.len()] = cp;
            let opts =
                Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
            for (event, r) in Parser::new_ext(&input, opts).into_offset_iter().take(60000) {
                let mut cf = CharFormat {
                    size: insertion.size,
                    foreground: accent,
                    ..Default::default()
                };
                cf.mask = match event {
                    Event::Start(Tag::Heading { level, .. }) => {
                        cf.height = font.heading_half_points(level as u8) * 10;
                        CFM_SIZE | CFM_BOLD | CFM_COLOR
                    }
                    Event::Start(Tag::Strong | Tag::TableHead) => CFM_BOLD,
                    Event::Start(Tag::Emphasis) => CFM_ITALIC,
                    Event::Start(Tag::Strikethrough) => 8,
                    Event::Start(Tag::Link { .. } | Tag::Image { .. }) => CFM_COLOR | 4,
                    Event::Start(Tag::BlockQuote(_)) => CFM_ITALIC | CFM_COLOR,
                    Event::Start(Tag::CodeBlock(_)) | Event::Code(_) | Event::TaskListMarker(_) => {
                        CFM_COLOR
                    }
                    _ => continue,
                };
                cf.effects = cf.mask & 15;
                let end = r.end - usize::from(input[..r.end].ends_with('\n'));
                if end > r.start {
                    // At the end of a closed inline span, new typing belongs
                    // to the surrounding text. Headings continue up to Enter.
                    if sel.start == sel.end
                        && sel.start > units[r.start]
                        && (sel.start < units[end]
                            || (sel.start == units[end] && cf.mask & CFM_SIZE != 0))
                    {
                        insertion.effects |= cf.effects;
                        if cf.mask & CFM_SIZE != 0 {
                            insertion.height = cf.height;
                        }
                        if cf.mask & CFM_COLOR != 0 {
                            insertion.foreground = cf.foreground;
                        }
                    }
                    self.select(units[r.start], units[end]);
                    set(1, &cf);
                }
            }
        }
        self.select(sel.start, sel.end);
        if sel.start == sel.end {
            set(1, &insertion);
        }
        if self.top_character() != top {
            self.scroll_to(top);
        }
        self.set_modified(saved);
        self.send(EM_SETEVENTMASK, 0, mask);
        if visible {
            self.send(WM_SETREDRAW, 1, 0);
            unsafe {
                windows_sys::Win32::Graphics::Gdi::InvalidateRect(self.0, null(), 1);
            }
        }
        Ok(())
    }
}
