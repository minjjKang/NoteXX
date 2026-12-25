use super::*;
use pulldown_cmark::{CodeBlockKind, TagEnd};
use std::ops::Range as Span;

// Markers and paragraph breaks use Rich Edit UTF-16 offsets, so soft wraps
// don't affect which syntax belongs to the current line.
#[derive(Default)]
pub struct Syntax {
    breaks: Vec<i32>,
    markers: Vec<Range>,
    shown: Span<usize>,
    last_end: usize,
}

impl Syntax {
    pub fn new(text: &str) -> Self {
        Self {
            breaks: text
                .encode_utf16()
                .enumerate()
                .filter_map(|(i, c)| (c == 13).then_some(i as i32))
                .collect(),
            ..Self::default()
        }
    }
    pub(super) fn record(&mut self, event: &Event<'_>, r: Span<usize>, s: &str, units: &[i32]) {
        let mut hide = |span: Span<usize>| {
            let mut start = span.start;
            for line in s[span].split_inclusive('\n') {
                let end = start + line.trim_end_matches('\n').len();
                if end > start {
                    self.markers.push(Range {
                        start: units[start],
                        end: units[end],
                    });
                }
                start += line.len();
            }
        };
        let raw = &s[r.clone()];
        let mut delimit = |n| {
            hide(r.start..r.start + n);
            hide(r.end - n..r.end);
        };
        match event {
            Event::Start(Tag::Strong) => delimit(2),
            Event::Start(Tag::Emphasis) => delimit(1),
            Event::Start(Tag::Strikethrough) => delimit(if raw.starts_with("~~") { 2 } else { 1 }),
            Event::Code(_) => delimit(raw.bytes().take_while(|&b| b == 96).count()),
            Event::Start(Tag::Link { .. } | Tag::Image { .. }) => {
                hide(r.start..r.start + if raw.starts_with("![") { 2 } else { 1 });
            }
            Event::End(TagEnd::Image | TagEnd::Link | TagEnd::Heading(_)) => {
                // After the final child comes the link destination, optional
                // closing hashes or the underline of a Setext heading.
                if self.last_end < r.end {
                    hide(self.last_end..r.end);
                }
            }
            Event::Start(Tag::Heading { .. }) => {
                let rest = raw.trim_start_matches('#');
                if rest.len() < raw.len()
                    && (rest.is_empty() || rest.starts_with([' ', '\t', '\n']))
                {
                    hide(r.start..r.end - rest.trim_start_matches([' ', '\t']).len());
                }
            }
            Event::Start(Tag::BlockQuote(_)) => {
                let mut pos = r.start;
                for line in raw.split_inclusive('\n') {
                    let rest = line.trim_start_matches([' ', '\t']);
                    if let Some(body) = rest.strip_prefix('>') {
                        let start = pos + line.len() - rest.len();
                        hide(start..start + 1 + usize::from(body.starts_with([' ', '\t'])));
                    }
                    pos += line.len();
                }
            }
            Event::Start(Tag::Item) if raw.starts_with(['-', '*', '+']) => {
                hide(r.start..r.start + 1)
            }
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_))) => {
                let first = raw.split('\n').next().unwrap();
                hide(r.start..r.start + first.len());
            }
            Event::End(TagEnd::CodeBlock) if self.last_end < r.end => hide(self.last_end..r.end),
            _ => {}
        }
        self.last_end = if matches!(event, Event::Start(_)) {
            r.start
        } else {
            r.end
        };
    }

    fn selected(&self, sel: Range) -> Span<usize> {
        let first = self.breaks.partition_point(|&cp| cp < sel.start);
        let last = self.breaks.partition_point(|&cp| cp < sel.end);
        let begin = if first == 0 {
            0
        } else {
            self.markers
                .partition_point(|m| m.start <= self.breaks[first - 1])
        };
        let end = self.breaks.get(last).map_or(self.markers.len(), |&cp| {
            self.markers.partition_point(|m| m.start < cp)
        });
        begin..end
    }
    fn hidden(&self, doc: &ITextDocument, range: Span<usize>, hide: bool) {
        for m in &self.markers[range] {
            unsafe {
                let _ = doc
                    .Range(m.start, m.end)
                    .and_then(|r| r.GetFont())
                    .and_then(|f| f.SetHidden(-i32::from(hide)));
            }
        }
    }
    pub(super) fn apply(&mut self, doc: &ITextDocument, sel: Range) {
        self.markers.sort_unstable_by_key(|m| m.start);
        self.shown = self.selected(sel);
        self.hidden(doc, 0..self.shown.start, true);
        self.hidden(doc, self.shown.end..self.markers.len(), true);
    }
    pub fn reveal(&mut self, ed: Edit, selection: Range) {
        let next = self.selected(selection);
        if next == self.shown {
            return;
        }
        let Some(pause) = Pause::new(ed) else { return };
        let mask = ed.send(EM_SETEVENTMASK, 0, 0);
        let saved = ed.modified();
        self.hidden(&pause.0, self.shown.clone(), true);
        self.hidden(&pause.0, next.clone(), false);
        self.shown = next;
        // Changing hidden runs reflows text without moving the native caret.
        if selection.start == selection.end {
            ed.command(EM_SCROLLCARET);
        }
        ed.set_modified(saved);
        ed.send(EM_SETEVENTMASK, 0, mask);
    }
}
