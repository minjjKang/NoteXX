use super::*;
mod syntax;
use pulldown_cmark::{Event, Options, Parser, Tag};
pub use syntax::Syntax;
use windows::Win32::UI::Controls::RichEdit::{tomResume, tomSuspend, ITextDocument};

// Suspend history only while applying display attributes. Clearing the undo
// buffer would also discard the user's edits.
struct Pause(ITextDocument);
impl Pause {
    fn new(ed: Edit) -> Option<Self> {
        let doc = ed.text_document()?;
        unsafe {
            doc.Undo(tomSuspend.0).ok()?;
        }
        Some(Self(doc))
    }
}
impl Drop for Pause {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.Undo(tomResume.0);
        }
    }
}
impl Edit {
    pub fn caret_bounds(self) -> Option<(i32, windows_sys::Win32::Foundation::RECT)> {
        use windows_sys::Win32::System::Threading::GetCurrentThreadId;
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            (GetGUIThreadInfo(GetCurrentThreadId(), &mut info) != 0 && info.hwndCaret == self.0)
                .then(|| (self.selection().start, info.rcCaret))
        }
    }

    // Rich Edit expands selections inside hidden text to the entire run.
    // A search result or an image URL must refer to exactly its source range.
    pub fn select_exact(self, range: Range) -> bool {
        self.select(range.start, range.end);
        let actual = self.selection();
        if actual == range {
            return true;
        }
        let Some(pause) = Pause::new(self) else {
            return false;
        };
        let saved = self.modified();
        let mask = self.send(EM_SETEVENTMASK, 0, 0);
        unsafe {
            let _ = pause
                .0
                .Range(actual.start.min(range.start), actual.end.max(range.end))
                .and_then(|r| r.GetFont())
                .and_then(|f| f.SetHidden(0));
        }
        self.set_modified(saved);
        self.send(EM_SETEVENTMASK, 0, mask);
        self.select(range.start, range.end);
        self.selection() == range
    }

    pub fn style(
        self,
        font: Font,
        ink: u32,
        accent: u32,
        source: Option<(&str, i32)>,
        mut syntax: Option<&mut Syntax>,
        pictures: &mut Pictures,
    ) -> io::Result<()> {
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
        let pause =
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
        // Clear inherited attributes as well as explicit ones, including
        // the final empty paragraph after an image is deleted.
        unsafe {
            if let Ok(all) = pause.0.Range(0, self.len() + 1) {
                let _ = all.GetFont().and_then(|f| f.SetHidden(0));
                let _ = all.GetPara().and_then(|p| p.SetSpaceBefore(0.0));
            }
        }
        set(4, &base);
        let mut insertion = base;
        if let Some((text, width)) = source {
            let input = text.replace('\r', "\n");
            let mut images = Pictures::styled(self, width);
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
                if let Some(syntax) = syntax.as_deref_mut() {
                    syntax.record(&event, r.clone(), &input, &units);
                }
                if let Event::Start(Tag::Image { dest_url, .. }) = &event {
                    if dest_url.starts_with("notexx-image:") {
                        let start = input[..r.start].rfind('\n').map_or(0, |i| i + 1);
                        images.push(
                            pictures,
                            crate::images::Link::new(dest_url, &input, r.clone()),
                            units[start],
                        );
                    }
                }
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
            images.reserve(&pause.0);
            *pictures = images;
            if let Some(syntax) = syntax {
                syntax.apply(&pause.0, sel);
            }
        } else {
            *pictures = Pictures::default();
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
