//! Convert Markdown to native Rich Edit paragraphs. Only our renderer emits RTF
//! commands. All document strings are escaped, including inline HTML.
use crate::font::Font;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::fmt::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Heading(u8),
    Bold,
    Italic,
    Strike,
    Quote,
    Code,
    Bullet,
    Number,
    Task,
    Link,
}

impl Mark {
    pub fn block(self) -> bool {
        matches!(
            self,
            Self::Heading(_) | Self::Quote | Self::Bullet | Self::Number | Self::Task
        )
    }

    // Selection offsets in the returned replacement use UTF-16 indices.
    pub fn apply(self, selected: &str) -> (String, i32, i32) {
        let units = |s: &str| s.encode_utf16().count() as i32;
        if self.block() {
            let mark = match self {
                Self::Heading(level) => format!("{} ", "#".repeat(level as usize)),
                Self::Bullet => "- ".into(),
                Self::Task => "- [ ] ".into(),
                Self::Quote => "> ".into(),
                Self::Number => "1. ".into(),
                _ => unreachable!(),
            };
            let prefix = |i: usize| {
                if self == Self::Number {
                    format!("{}. ", i + 1)
                } else {
                    mark.clone()
                }
            };
            let has_prefix = selected
                .split('\r')
                .enumerate()
                .all(|(i, line)| line.starts_with(&prefix(i)));
            let mut result = String::new();
            for (i, line) in selected.split('\r').enumerate() {
                if i > 0 {
                    result.push('\r');
                }
                let marker = prefix(i);
                if has_prefix {
                    result.push_str(&line[marker.len()..]);
                } else {
                    result.push_str(&marker);
                    let line = if matches!(self, Self::Heading(_)) {
                        let rest = line.trim_start_matches('#');
                        if rest.len() != line.len() {
                            rest.strip_prefix(' ').unwrap_or(line)
                        } else {
                            line
                        }
                    } else {
                        line
                    };
                    result.push_str(line);
                }
            }
            let end = units(&result);
            return (result, if selected.is_empty() { end } else { 0 }, end);
        }
        if self == Self::Link {
            let label = if selected.is_empty() {
                "링크"
            } else {
                selected
            };
            let result = format!("[{label}](https://)");
            let end = units(&result) - 1;
            return (result, end - 8, end);
        }
        let (before, after) = match self {
            Self::Bold => ("**", "**"),
            Self::Italic => ("*", "*"),
            Self::Strike => ("~~", "~~"),
            Self::Code if selected.contains('\r') => ("```\r", "\r```"),
            Self::Code => ("`", "`"),
            _ => unreachable!(),
        };
        if let Some(plain) = selected
            .strip_prefix(before)
            .and_then(|s| s.strip_suffix(after))
        {
            return (plain.to_owned(), 0, units(plain));
        }
        let start = units(before);
        (
            format!("{before}{selected}{after}"),
            start,
            start + units(selected),
        )
    }
}

// Keep each marker one UTF-16 unit wide so Rich Edit can map clicks to source.
#[cfg(windows)]
const TASK_FACE: &str = "Segoe Fluent Icons";
#[cfg(not(windows))]
const TASK_FACE: &str = "Segoe UI Symbol";

pub fn task_marker(done: bool) -> char {
    match (cfg!(windows), done) {
        (true, false) => '\u{e739}',
        (true, true) => '\u{e73d}',
        (false, false) => '☐',
        (false, true) => '☑',
    }
}

fn escape(out: &mut String, text: &str) {
    for ch in text.encode_utf16() {
        match ch {
            92 | 123 | 125 => {
                out.push('\\');
                out.push(ch as u8 as char);
            }
            10 => out.push_str(r"\line "),
            9 => out.push_str(r"\tab "),
            32..=126 => out.push(ch as u8 as char),
            0..=31 => (),
            _ => write!(out, r"\u{}?", ch as i16).unwrap(),
        }
    }
}

struct Writer {
    base: String,
    out: String,
    lists: Vec<Option<u64>>,
    quote: usize,
    starts: Vec<usize>,
    offset: usize,
    bullet: Option<String>,
    code: bool,
    has_text: bool,
    image_space: i32,
    table_columns: usize,
    cell: usize,
    width: i32,
}

impl Writer {
    fn left(&self) -> usize {
        self.lists.len().min(12) * 320 + self.quote.min(10) * 260
    }
    fn start(&mut self, mut kind: &str) {
        self.has_text = false;
        self.image_space = 0;
        if !self.starts.is_empty() {
            self.out.push_str(r"\par ");
        }
        self.starts.push(self.offset);
        let left = self.left();
        if kind.is_empty() {
            kind = if self.lists.is_empty() {
                r"\sa125"
            } else {
                r"\sa45"
            };
        }
        write!(
            self.out,
            r"\pard\plain{}\cf1\sl290\slmult1\li{left}{kind}",
            self.base
        )
        .unwrap();
        if self.quote > 0 {
            self.out.push_str(r"\i\cf3");
        }
        if self.bullet.is_some() {
            self.out.push_str(r"\fi-300");
        }
        self.out.push(' ');
        if self.quote > 0 && self.bullet.is_none() {
            self.out.push_str(r"{\cf2\b \u9614?}  ");
        }
    }
    fn marker(&mut self) {
        if let Some(marker) = self.bullet.take() {
            self.out.push_str(r"{\cf2\b ");
            escape(&mut self.out, &marker);
            self.out.push_str(r"}  ");
        }
    }
    fn text(&mut self, text: &str) {
        self.marker();
        self.has_text |= !text.trim().is_empty();
        escape(&mut self.out, text);
    }
    fn row(&mut self, header: bool) {
        self.start(if header {
            r"\b\cf2\sb100\sa70"
        } else {
            r"\sa50"
        });
        for i in 1..self.table_columns.min(32) {
            write!(
                self.out,
                r"\tx{} ",
                self.width.max(1200) * i as i32 / self.table_columns as i32
            )
            .unwrap();
        }
        self.cell = 0;
    }
}

#[cfg(target_os = "macos")]
#[derive(serde::Serialize)]
pub struct MacImage {
    uri: String,
    file: String,
    width: Option<u32>,
    offset: Option<usize>,
    alt: String,
}

pub struct Rendered {
    #[cfg(target_os = "macos")]
    pub images: Vec<MacImage>,
    #[cfg(windows)]
    pub has_table: bool,
    #[cfg(windows)]
    pub images: Vec<(crate::images::Link, usize, crate::images::Picture)>,
    pub rtf: String,
    #[cfg(any(windows, test))]
    pub starts: Vec<i32>,
    pub tasks: Vec<(usize, i32, bool)>,
}

#[cfg(test)]
pub fn render(markdown: &str, dark: bool, width_twips: i32) -> Rendered {
    render_with_font(
        markdown,
        dark,
        width_twips,
        Font::default(),
        crate::accent::colors(dark),
    )
}

pub fn render_with_font(
    markdown: &str,
    dark: bool,
    width_twips: i32,
    font: Font,
    colors: crate::accent::Colors,
) -> Rendered {
    let mut out = String::with_capacity(markdown.len().saturating_add(1024));
    out.push_str(r"{\rtf1\ansi\ansicpg1252\deff0\uc1{\fonttbl{\f0\fnil\fcharset1 ");
    // Font names in legacy RTF headers are code-page dependent. The
    // control receives the exact UTF-16 family after streaming.
    let name = font.name();
    if name.is_ascii() {
        escape(&mut out, &name.replace(';', ""));
    } else {
        out.push_str("Arial");
    }
    out.push_str(r";}{\f1\fnil\fcharset0 ");
    out.push_str(TASK_FACE);
    out.push_str(r";}}{\colortbl;");
    let mut base = format!(r"\f0\fs{}", font.size as i32 * 2);
    if font.style.bold() {
        base.push_str(r"\b");
    }
    if font.style.italic() {
        base.push_str(r"\i");
    }
    let colors = if dark {
        [
            0xf1f2f4,
            colors.accent,
            0xb2bdc7,
            colors.soft,
            colors.accent,
        ]
    } else {
        [
            0x20252a,
            colors.accent,
            0x566772,
            colors.soft,
            colors.accent,
        ]
    };
    for c in colors {
        write!(
            out,
            r"\red{}\green{}\blue{};",
            c >> 16,
            (c >> 8) & 255,
            c & 255
        )
        .unwrap();
    }
    out.push('}');
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    let mut w = Writer {
        base,
        out,
        lists: Vec::new(),
        quote: 0,
        starts: Vec::new(),
        offset: 0,
        bullet: None,
        code: false,
        has_text: false,
        image_space: 0,
        table_columns: 0,
        cell: 0,
        width: width_twips,
    };
    let input = markdown.replace('\r', "\n");
    let mut events = Parser::new_ext(&input, options)
        .into_offset_iter()
        .peekable();
    let mut tasks = Vec::new();
    let (mut byte_task, mut cp_task) = (0, 0);
    let mut images = Vec::new();
    #[cfg(target_os = "macos")]
    let (mut last_image, mut utf16_image) = (0, 0);
    #[cfg(windows)]
    let mut budget = crate::images::BUDGET;
    while let Some((event, range)) = events.next() {
        w.offset = range.start;
        match event {
            Event::Start(tag) => match tag {
                Tag::Heading { level, .. } => {
                    w.marker();
                    let size = font.heading_half_points(level as u8);
                    let space = if w.starts.is_empty() { 0 } else { 170 };
                    w.start(&format!(r"\b\fs{size}\sb{space}\sa115\sl260\slmult1"));
                }
                Tag::Paragraph if w.bullet.is_none() => w.start(""),
                Tag::BlockQuote(_) => {
                    w.marker();
                    w.quote += 1;
                }
                Tag::List(start) => {
                    w.marker();
                    w.lists.push(start);
                }
                Tag::Item => {
                    w.bullet = Some(if let Some(Some(n)) = w.lists.last_mut() {
                        let s = format!("{n}.");
                        *n = n.saturating_add(1);
                        s
                    } else if w.lists.len() > 1 {
                        "◦".into()
                    } else {
                        "•".into()
                    });
                    w.start("");
                }
                Tag::CodeBlock(_) => {
                    w.marker();
                    w.code = true;
                    w.start(r"\cf5\highlight4\sb60\sa180\sl295\slmult1");
                }
                Tag::HtmlBlock => {
                    w.marker();
                    w.start(r"\cf3\sa150");
                }
                Tag::Table(align) => {
                    w.marker();
                    w.table_columns = align.len();
                }
                Tag::TableHead => w.row(true),
                Tag::TableRow => w.row(false),
                Tag::TableCell => {
                    if w.cell > 0 {
                        w.out.push_str(r"\tab ");
                    }
                    w.cell += 1;
                }
                #[cfg(target_os = "macos")]
                Tag::Image { ref dest_url, .. } if crate::image_link::parse(dest_url).is_some() => {
                    let (file, width) = crate::image_link::parse(dest_url).unwrap();
                    // Keep the offset of this occurrence, including when the same PNG is reused.
                    let offset = input[range.clone()]
                        .rfind("](")
                        .map(|i| range.start + i + 2)
                        .filter(|&i| {
                            i >= last_image && input[i..range.end].starts_with(dest_url.as_ref())
                        })
                        .map(|i| {
                            utf16_image += input[last_image..i].encode_utf16().count();
                            last_image = i;
                            utf16_image
                        });
                    let mut alt = String::new();
                    let mut depth = 1;
                    for (event, _) in events.by_ref() {
                        match event {
                            Event::Start(Tag::Image { .. }) => depth += 1,
                            Event::End(TagEnd::Image) => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            Event::Text(s) | Event::Code(s) => alt.push_str(&s),
                            _ => (),
                        }
                    }
                    w.text(&format!("\u{e000}{}\u{e001}", images.len()));
                    images.push(MacImage {
                        uri: dest_url.to_string(),
                        file: file.to_owned(),
                        width,
                        offset,
                        alt,
                    });
                }
                #[cfg(windows)]
                Tag::Image { ref dest_url, .. } if dest_url.starts_with("notexx-image:") => {
                    w.marker();
                    if let Some(pic) = crate::images::picture(dest_url, width_twips, &mut budget) {
                        // Anchor pictures before the following text without
                        // inserting a selectable object in the Rich Edit story.
                        if w.has_text || w.starts.is_empty() {
                            w.start("");
                        }
                        w.image_space += pic.th + crate::images::GAP;
                        write!(w.out, r"\sb{} ", w.image_space + crate::images::GAP).unwrap();
                        images.push((
                            crate::images::Link::new(dest_url, &input, range),
                            w.starts.len() - 1,
                            pic,
                        ));
                        for (part, _) in events.by_ref() {
                            if matches!(part, Event::End(TagEnd::Image)) {
                                break;
                            }
                        }
                    } else {
                        w.out.push_str(r"{\cf3\i [");
                    }
                }
                Tag::Strong
                | Tag::Emphasis
                | Tag::Strikethrough
                | Tag::Link { .. }
                | Tag::Image { .. } => {
                    w.marker();
                    w.out.push_str(match tag {
                        Tag::Strong => r"{\b ",
                        Tag::Emphasis => r"{\i ",
                        Tag::Strikethrough => r"{\strike ",
                        Tag::Link { .. } => r"{\cf2\ul ",
                        _ => r"{\cf3\i [",
                    });
                }
                _ => (),
            },
            Event::End(tag) => match tag {
                TagEnd::Strong | TagEnd::Emphasis | TagEnd::Strikethrough | TagEnd::Link => {
                    w.out.push('}')
                }
                TagEnd::Image => w.out.push_str("]}"),
                TagEnd::BlockQuote(_) => w.quote = w.quote.saturating_sub(1),
                TagEnd::List(_) => {
                    w.lists.pop();
                }
                TagEnd::Item => w.marker(),
                TagEnd::CodeBlock => w.code = false,
                _ => (),
            },
            Event::Text(s) | Event::Html(s) | Event::InlineHtml(s) => {
                let last_code_line =
                    w.code && matches!(events.peek(), Some((Event::End(TagEnd::CodeBlock), _)));
                w.text(if last_code_line {
                    s.strip_suffix('\n').unwrap_or(&s)
                } else {
                    &s
                });
            }
            Event::Code(s) => {
                w.marker();
                w.out.push_str(r"{\cf5\highlight4 ");
                w.text(&s);
                w.out.push('}');
            }
            Event::Rule => {
                w.start(r"\cf3\sa150");
                w.text("──────────────");
            }
            Event::SoftBreak if w.has_text => w.text(" "),
            Event::HardBreak => w.out.push_str(r"\line "),
            Event::TaskListMarker(done) => {
                cp_task += input[byte_task..range.start].encode_utf16().count() as i32;
                byte_task = range.start;
                tasks.push((w.starts.len().saturating_sub(1), cp_task + 1, done));
                w.bullet = None;
                let indent = i32::from(font.size) * 28;
                let size = (i32::from(font.size) * 18 + 5) / 10;
                let left = w.left();
                let label = left as i32 - 300 + indent;
                let color = if done { 2 } else { 3 };
                write!(
                    w.out,
                    r"\ql\li{label}\fi-{indent}\tx{label}{{\f1\fs{size}\cf{color}\b0\i0 "
                )
                .unwrap();
                escape(&mut w.out, task_marker(done).encode_utf8(&mut [0; 4]));
                w.out.push_str(r"}\tab ");
            }
            _ => (),
        }
    }
    // Terminate the final paragraph so Rich Edit retains its picture
    // spacing or hanging indent. Clear spacing on the implicit last line.
    if w.image_space > 0 {
        w.out.push_str(r"\par\pard\sb0 ");
    } else if tasks.last().is_some_and(|t| t.0 + 1 == w.starts.len()) {
        w.out.push_str(r"\par");
    }
    w.out.push('}');
    // CommonMark byte offsets and Rich Edit UTF-16 character positions differ.
    // Convert the sorted block boundaries in one pass.
    #[cfg(any(windows, test))]
    let (mut byte, mut cp) = (0, 0);
    #[cfg(any(windows, test))]
    let starts = w
        .starts
        .into_iter()
        .map(|offset| {
            let offset = offset.max(byte);
            cp += input[byte..offset].encode_utf16().count() as i32;
            byte = offset;
            cp
        })
        .collect();
    Rendered {
        rtf: w.out,
        tasks,
        #[cfg(any(windows, test))]
        starts,
        images,
        #[cfg(windows)]
        has_table: w.table_columns != 0,
    }
}

#[cfg(any(windows, test))]
#[derive(Default)]
pub struct ScrollMap(Vec<(i32, i32)>);
#[cfg(any(windows, test))]
impl ScrollMap {
    pub fn build(source_len: i32, starts: Vec<i32>, preview: &[u16]) -> Self {
        let breaks = preview
            .iter()
            .enumerate()
            .filter(|(_, ch)| **ch == 13)
            .map(|(i, _)| i as i32 + 1);
        let mut anchors: Vec<_> = starts
            .into_iter()
            .zip(std::iter::once(0).chain(breaks))
            .collect();
        anchors.push((source_len, preview.len() as i32));
        Self(anchors)
    }
    pub fn preview_pos(&self, source_pos: i32) -> i32 {
        self.translate(source_pos, |(src, dst)| (src, dst))
    }
    pub fn source_pos(&self, preview_pos: i32) -> i32 {
        self.translate(preview_pos, |(src, dst)| (dst, src))
    }
    fn translate(&self, pos: i32, axes: impl Fn((i32, i32)) -> (i32, i32)) -> i32 {
        let i = self.0.partition_point(|&point| axes(point).0 <= pos);
        if i == 0 {
            return 0;
        }
        let (a, b) = axes(self.0[i - 1]);
        let Some((c, d)) = self.0.get(i).copied().map(axes) else {
            return b;
        };
        b + ((pos - a) as i64 * (d - b) as i64 / (c - a).max(1) as i64) as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "macos")]
    #[test]
    fn image_links_preserve_each_utf16_offset_and_skip_code() {
        let uri = "notexx-image:0123456789abcdef0123456789abcdef.png";
        let source = format!("한글💡 ![첫]({uri})\n`![코드]({uri})` ![둘]({uri}#width=156)");
        let rendered = render(&source, false, 4200);
        assert_eq!(rendered.images.len(), 2);
        for (link, at) in rendered
            .images
            .iter()
            .zip([source.find(uri).unwrap(), source.rfind(uri).unwrap()])
        {
            assert_eq!(link.offset, Some(source[..at].encode_utf16().count()));
        }
        assert_eq!(rendered.images[1].width, Some(156));
        assert_eq!(rendered.images[1].alt, "둘");
    }

    #[test]
    fn maps_paragraph_boundaries_in_utf16() {
        let source = "# 🌱\r\r가나다\r\r- [ ] item";
        let rendered = render(source, false, 3000);
        assert_eq!(rendered.starts, [0, 6, 11]);
        let text: Vec<u16> = "🌱\r가나다\r☐ item".encode_utf16().collect();
        let map = ScrollMap::build(source.encode_utf16().count() as i32, rendered.starts, &text);
        assert_eq!(map.preview_pos(0), 0);
        assert_eq!(map.preview_pos(6), 3);
        assert_eq!(map.preview_pos(11), 7);
        assert_eq!(map.preview_pos(300), text.len() as i32);
        assert_eq!(map.source_pos(0), 0);
        assert_eq!(map.source_pos(3), 6);
        assert_eq!(map.source_pos(7), 11);
        assert_eq!(map.source_pos(300), source.encode_utf16().count() as i32);
    }
    #[test]
    fn format_selection_uses_utf16() {
        assert_eq!(Mark::Bold.apply("가💡"), ("**가💡**".to_string(), 2, 5));
        assert_eq!(Mark::Italic.apply(""), ("**".to_string(), 1, 1));
        assert_eq!(Mark::Number.apply("가\r나").0, "1. 가\r2. 나");
        assert_eq!(Mark::Task.apply("- [ ] one\r- [ ] two").0, "one\rtwo");
        assert_eq!(Mark::Heading(2).apply("# title").0, "## title");
        assert_eq!(Mark::Link.apply("💡").1, 5);
    }
    #[test]
    fn preview_uses_the_selected_accent_in_rgb_order() {
        use crate::accent::{self, Accent};
        let preview = render_with_font(
            "# 제목",
            false,
            3000,
            Font::default(),
            accent::resolve(Accent::Custom, 0x820022, false),
        );
        assert!(preview.rtf.contains(r"\red130\green0\blue34;"));
    }

    #[test]
    fn render_blocks_inline_unicode() {
        let rtf = render(
            "# Hello\r\r- [x] done\r- **bold** and ~~strike~~\r\r> 가💡\r\r```rs\rfn foo() {}\r```",
            false,
            4200,
        )
        .rtf;
        assert!(rtf.is_ascii());
        for part in [
            r"\fs44",
            #[cfg(windows)]
            r"\u-6339?",
            #[cfg(not(windows))]
            r"\u9745?",
            r"{\b bold}",
            r"{\strike strike}",
            r"\u-21504?",
            r"\u-10179?\u-9055?",
            r"foo() \{\}",
        ] {
            assert!(rtf.contains(part), "missing {part} in {rtf}");
        }
    }
    #[test]
    fn markdown_never_becomes_active_content() {
        let rtf = render(
            r"`{\object\objdata 123}` ![img](https://example.com/x) <script>",
            true,
            5000,
        )
        .rtf;
        assert!(!rtf.contains(r"{\object"));
        assert!(rtf.contains(r"\{\\object\\objdata 123\}"));
        assert!(!rtf.contains("https://"));
        assert!(rtf.contains("<script>"));
    }
    #[test]
    fn native_table_tabs() {
        let rtf = render("|a|b|\n|-|-|\n|1|2|", false, 4900).rtf;
        assert!(rtf.contains(r"\tx2450 "));
        assert!(rtf.contains(r"1\tab 2"));
    }
}
