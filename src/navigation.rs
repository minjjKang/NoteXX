//! Pro navigation sizes in logical pixels (Windows DIPs or AppKit points).
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Navigation {
    // Keep the original pro.json field for existing three-column installations.
    pub widths: [i32; 2],
    pub stacked: bool,
    pub stack_width: i32,
    pub book_height: i32,
}

#[repr(C)]
#[derive(Debug, PartialEq, Eq)]
pub struct PaneSizes {
    pub books: i32,
    pub notes: i32,
    pub height: i32,
    pub stacked: bool,
}

const MIN_BOOKS: i32 = 156;
const MIN_NOTES: i32 = 190;
const MIN_EDITOR: i32 = 380;
const MIN_TOP: i32 = 120;
const MIN_BOTTOM: i32 = 146;
pub const MIN_STACK_HEIGHT: i32 = MIN_TOP + MIN_BOTTOM;

fn preferred(saved: i32, default: i32, min: i32, max: i32) -> i32 {
    let value = if saved <= 0 { default } else { saved };
    value.clamp(min, max.max(min))
}

impl Navigation {
    pub fn sizes(self, width: i32, height: i32) -> PaneSizes {
        let available = width.max(0) - MIN_EDITOR;
        let height = height.max(0);
        if self.stacked {
            let side = preferred(self.stack_width, 224, MIN_NOTES, available);
            return PaneSizes {
                books: side,
                notes: side,
                height: preferred(
                    self.book_height,
                    height / 3,
                    MIN_TOP,
                    height.max(MIN_STACK_HEIGHT) - MIN_BOTTOM,
                ),
                stacked: true,
            };
        }
        let books = preferred(
            self.widths[0],
            (width / 6).clamp(172, 214),
            MIN_BOOKS,
            available - MIN_NOTES,
        );
        PaneSizes {
            books,
            notes: preferred(
                self.widths[1],
                (width / 5).clamp(194, 262),
                MIN_NOTES,
                available - books,
            ),
            height,
            stacked: false,
        }
    }

    // Only dragging a separator changes the saved size. Shrinking the window
    // temporarily constrains the panes without forgetting either arrangement.
    pub fn drag(&mut self, width: i32, height: i32, first: bool, position: i32) {
        let panes = self.sizes(width, height);
        let available = width.max(0) - MIN_EDITOR;
        match (self.stacked, first) {
            (true, true) => {
                self.book_height =
                    position.clamp(MIN_TOP, (height.max(0) - MIN_BOTTOM).max(MIN_TOP))
            }
            (true, false) => self.stack_width = position.clamp(MIN_NOTES, available.max(MIN_NOTES)),
            (false, true) => {
                self.widths[0] = position.clamp(MIN_BOOKS, (available - panes.notes).max(MIN_BOOKS))
            }
            (false, false) => {
                self.widths[1] = position
                    .saturating_sub(panes.books)
                    .clamp(MIN_NOTES, (available - panes.books).max(MIN_NOTES))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_dividers_keep_both_layouts_when_switching_and_resizing() {
        let mut nav = Navigation::default();
        nav.drag(1140, 620, true, 241);
        nav.drag(1140, 620, false, 498);
        nav.drag(1140, 620, true, 226);
        assert_eq!(nav.widths, [226, 257]);
        let columns = nav.sizes(1140, 620);
        assert_eq!(columns.books + columns.notes, 483);
        nav.stacked = true;
        nav.drag(1140, 620, true, 270);
        nav.drag(1140, 620, false, 350);
        let stacked = nav.sizes(1140, 620);
        assert_eq!(
            (stacked.books, stacked.notes, stacked.height),
            (350, 350, 270)
        );
        assert_eq!(nav.sizes(640, 350).height, 204);
        assert_eq!(nav.sizes(640, 350).books, 260);
        nav.stacked = false;
        assert_eq!(nav.sizes(1140, 620), columns);
        nav.stacked = true;
        assert_eq!(nav.sizes(1140, 620), stacked);
    }

    #[test]
    fn dragging_past_either_edge_keeps_all_panes_usable() {
        for stacked in [false, true] {
            let mut nav = Navigation {
                stacked,
                ..Default::default()
            };
            for position in [i32::MAX, i32::MIN] {
                for first in [true, false] {
                    nav.drag(800, 310, first, position);
                    let sizes = nav.sizes(800, 310);
                    assert!(sizes.books >= MIN_BOOKS && sizes.notes >= MIN_NOTES);
                    if stacked {
                        assert!((MIN_TOP..=310 - MIN_BOTTOM).contains(&sizes.height));
                        assert!(sizes.notes <= 420);
                    } else {
                        assert!(sizes.books + sizes.notes <= 420);
                    }
                }
            }
        }
    }
}
