use super::{wide, Edit, EM_SCROLLCARET, MAX_BYTES};
use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag};

// An empty replacement removes the current, empty item.
fn continuation(line: &str, caret: usize) -> Option<String> {
    let spaces = [' ', '\t'];
    let item = line.trim_start_matches(spaces);
    let indent = &line[..line.len() - item.len()];
    let mut next = format!("\r{indent}");
    let rest = match item.as_bytes().first()? {
        b'-' | b'+' | b'*' => {
            next.push_str(&item[..1]);
            &item[1..]
        }
        b'0'..=b'9' => {
            let n = item.bytes().take_while(u8::is_ascii_digit).count();
            if n > 9 || !item[n..].starts_with(['.', ')']) {
                return None;
            }
            let number = item[..n].parse::<u32>().ok()? + 1;
            next.push_str(&format!("{number:0n$}{}", &item[n..=n]));
            &item[n + 1..]
        }
        _ => return None,
    };
    if !rest.starts_with(spaces) {
        return None;
    }
    let mut body = rest.trim_start_matches(spaces);
    next.push_str(&rest[..rest.len() - body.len()]);
    if matches!(body.as_bytes(), [b'[', b' ' | b'x' | b'X', b']', ..])
        && (body.len() == 3 || body[3..].starts_with(spaces))
    {
        next.push_str("[ ] ");
        body = body[3..].trim_start_matches(spaces);
    }
    // The prefix is ASCII, so its byte length is also its UTF-16 length.
    if caret < line.len() - body.len() {
        return None;
    }
    if body.is_empty() {
        return Some(String::new());
    }
    // Markdown thematic breaks such as "* * *" aren't list items.
    let marker = item.as_bytes()[0] as char;
    if matches!(marker, '*' | '-')
        && item.trim_matches([' ', '\t', marker]).is_empty()
        && item.matches(marker).count() >= 3
    {
        return None;
    }
    Some(next)
}

impl Edit {
    pub fn list_enter(self) -> bool {
        self.try_list_enter().is_some()
    }

    fn try_list_enter(self) -> Option<()> {
        let r = self.selection();
        if r.start != r.end {
            return None;
        }
        let len = self.len();
        let line = self.line_block(r, len);
        let text = String::from_utf16(&self.slice(line.start, line.end)?).ok()?;
        let next = continuation(&text, (r.start - line.start) as usize)?;
        if len as usize + next.encode_utf16().count() > MAX_BYTES {
            return None;
        }
        // Only parse preceding paragraphs if a fence could be open.
        if ["~~~", "```"].iter().any(|s| {
            self.match_range(&wide(s), line.start, 0, true, true)
                .is_some()
        }) {
            let input = String::from_utf16(&self.slice(0, line.end)?)
                .ok()?
                .replace('\r', "\n");
            if Parser::new(&input)
                .into_offset_iter()
                .any(|(event, range)| {
                    range.end == input.len()
                        && matches!(
                            event,
                            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_)))
                        )
                })
            {
                return None;
            }
        }
        if next.is_empty() {
            self.select(line.start, line.end);
        }
        self.replace(&next);
        self.command(EM_SCROLLCARET);
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continues_markers_and_resets_completed_tasks() {
        for (line, next) in [
            ("- 메모", "\r- "),
            ("    * 중첩", "\r    * "),
            ("\t+ 한글", "\r\t+ "),
            ("9. 항목", "\r10. "),
            ("009) 항목", "\r010) "),
            ("- [x] 완료", "\r- [ ] "),
            ("+ [ ] 진행", "\r+ [ ] "),
            ("2. [X] 확인", "\r3. [ ] "),
            ("- ", ""),
            ("  10. ", ""),
            ("- [ ] ", ""),
        ] {
            assert_eq!(
                continuation(line, line.encode_utf16().count()).as_deref(),
                Some(next)
            );
        }
        for line in [
            "일반 문장",
            "-붙임",
            "1.2",
            "---",
            "* * *",
            "- - -",
            "1234567890. 값",
        ] {
            assert_eq!(continuation(line, line.len()), None);
        }
        assert_eq!(continuation("- [ ] 메모", 2), None);
    }
}
