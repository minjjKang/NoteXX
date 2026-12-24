//! Images occupy paragraph space, outside the selectable text. Painting
//! and pointer input share the same bounds in all three Markdown views.
use super::*;
use crate::{
    images::{self, Link, Picture, GAP},
    layout::{Rect, Scale},
};
use std::{collections::HashMap, rc::Rc};
use windows::Win32::UI::Controls::RichEdit::{
    tomAllowOffClient, tomClientCoord, tomConstants, ITextDocument,
};
use windows_sys::Win32::Graphics::Gdi::TA_BASELINE;

struct Row {
    cp: i32,
    space: i32,
    pictures: Vec<(Link, Rc<Picture>)>,
}

#[derive(Default)]
pub struct Pictures {
    hwnd: HWND,
    width: i32,
    rows: Vec<Row>,
    cache: HashMap<String, Rc<Picture>>,
    budget: usize,
}

impl Pictures {
    pub(super) fn styled(ed: Edit, width: i32) -> Self {
        Self {
            hwnd: ed.0,
            width,
            budget: images::BUDGET,
            ..Self::default()
        }
    }

    pub fn preview(ed: Edit, units: &[u16], images: Vec<(Link, usize, Picture)>) -> Self {
        let mut result = Self::styled(ed, 0);
        if images.is_empty() {
            return result;
        }
        // Use actual paragraph starts in the streamed preview, just like
        // task markers. Character counts in RTF differ from Markdown.
        let mut breaks = units.iter().enumerate().filter(|(_, c)| **c == 13);
        let (mut paragraph, mut cp) = (0, 0);
        for (link, index, pic) in images {
            while paragraph < index {
                let Some((pos, _)) = breaks.next() else { break };
                cp = pos as i32 + 1;
                paragraph += 1;
            }
            if paragraph == index {
                result.add(cp, link, Rc::new(pic));
            }
        }

        result
    }

    pub fn active(&self, ed: Edit) -> bool {
        self.hwnd == ed.0 && !self.rows.is_empty()
    }

    fn add(&mut self, cp: i32, link: Link, pic: Rc<Picture>) {
        if self.rows.last().is_none_or(|row| row.cp != cp) {
            self.rows.push(Row {
                cp,
                space: GAP,
                pictures: Vec::new(),
            });
        }
        let row = self.rows.last_mut().unwrap();
        row.space += pic.th + GAP;
        row.pictures.push((link, pic));
    }

    pub(super) fn push(&mut self, previous: &Self, link: Link, cp: i32) {
        let uri = &link.uri;
        let cached = self.cache.get(uri).or_else(|| {
            (previous.width == self.width)
                .then(|| previous.cache.get(uri))
                .flatten()
        });
        let pic = if let Some(pic) = cached {
            let Some(left) = self.budget.checked_sub(pic.cost) else {
                return;
            };
            self.budget = left;
            pic.clone()
        } else {
            let Some(pic) = images::picture(uri, self.width, &mut self.budget) else {
                return;
            };
            Rc::new(pic)
        };
        self.cache.insert(uri.clone(), pic.clone());
        self.add(cp, link, pic);
    }

    pub(super) fn reserve(&mut self, doc: &ITextDocument) {
        self.rows.retain(|row| unsafe {
            doc.Range(row.cp, row.cp)
                .and_then(|r| r.GetPara())
                .and_then(|p| p.SetSpaceBefore(row.space as f32 / 20.0))
                .is_ok()
        });
    }

    pub fn visit(
        &self,
        scale: Scale,
        zoom: i32,
        mut visit: impl FnMut(&Link, Rect, &Picture, Rect) -> bool,
    ) {
        let ed = Edit(self.hwnd);
        let Some(doc) = ed.text_document() else {
            return;
        };
        let mut client = windows_sys::Win32::Foundation::RECT::default();
        unsafe {
            GetClientRect(ed.0, &mut client);
        }
        let px = |tw: i32| {
            ((i64::from(tw) * i64::from(scale.0) * i64::from(zoom) + 72000) / 144000) as i32
        };
        let first = ed.top_character();
        let flags = tomConstants(tomClientCoord.0 | tomAllowOffClient.0 | TA_BASELINE as i32);
        for row in &self.rows[self.rows.partition_point(|row| row.cp < first)..] {
            // EM_POSFROMCHAR includes the leading paragraph space. Never
            // paint through the text baseline during a reflow or a stale
            // preview, even when the image was just reset to a larger size.
            let top = ed.point(row.cp).y;
            if top >= client.bottom {
                break;
            }
            let mut x = 0;
            let mut baseline = 0;
            let valid = unsafe {
                doc.Range(row.cp, row.cp).is_ok_and(|range| {
                    range.GetPoint(flags, &mut x, &mut baseline).is_ok()
                        && range
                            .GetPara()
                            .and_then(|p| p.GetSpaceBefore())
                            .is_ok_and(|v| (v * 20.0).round() as i32 == row.space)
                })
            };

            if !valid || top + px(row.space) >= baseline {
                continue;
            }
            let mut offset = GAP;
            for (link, pic) in &row.pictures {
                let y = top + px(offset);
                if y >= client.bottom {
                    return;
                }
                let h = px(offset + pic.th) - px(offset);
                let r = Rect::new(scale.px(4), y, px(pic.tw).max(1), h.max(1));
                let start = top + px(offset - GAP);
                offset += pic.th + GAP;
                let bottom = if offset == row.space {
                    top + px(offset)
                } else {
                    r.bottom()
                };
                let band = Rect::new(0, start, client.right, bottom - start);
                if bottom > 0 && visit(link, r, pic, band) {
                    return;
                }
            }
        }
    }
}
