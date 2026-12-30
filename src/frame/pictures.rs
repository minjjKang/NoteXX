use super::*;
use crate::images::Link;

pub(super) struct Drag {
    hwnd: HWND,
    link: Link,
    start: POINT,
    bounds: Rect,
    width: i32,
}

impl Drag {
    fn outline(&self) -> Rect {
        let r = self.bounds;
        Rect::new(
            r.x,
            r.y,
            self.width,
            (self.width as i64 * r.h as i64 / r.w as i64).max(1) as i32,
        )
    }
}

fn grip(r: Rect, scale: Scale) -> Rect {
    let size = scale.px(12).min(r.w).min(r.h);
    Rect::new(r.right() - size, r.bottom() - size, size, size)
}

impl Frame {
    pub fn cancel_image_drag(&self) -> bool {
        let Some(drag) = self.image_drag.take() else {
            return false;
        };
        unsafe {
            if GetCapture() == drag.hwnd {
                ReleaseCapture();
            }
            InvalidateRect(drag.hwnd, null(), 0);
        }
        true
    }
    unsafe fn draw_pictures(&self, pics: &edit::Pictures, dc: HDC, zoom: i32, palette: Palette) {
        let scale = self.scale.get();
        let saved = SaveDC(dc);
        let brush = GetStockObject(DC_BRUSH);
        pics.visit(scale, zoom, |link, r, bitmap, band| {
            // Native selection highlighting extends into paragraph spacing.
            // Clear just this reserved strip, including the empty right side.
            SetDCBrushColor(dc, palette.paper);
            FillRect(dc, &band.raw(), brush);
            bitmap.draw(dc, r);
            if link.offset.is_some() {
                let handle = grip(r, scale);
                SetDCBrushColor(dc, palette.accent);
                FillRect(dc, &handle.raw(), brush);
                FrameRect(dc, &handle.raw(), GetStockObject(WHITE_BRUSH));
            }
            false
        });
        if let Some(drag) = self.image_drag.borrow().as_ref() {
            let r = drag.outline();
            SetDCBrushColor(dc, palette.accent);
            FrameRect(dc, &r.raw(), brush);
            FrameRect(dc, &r.inset(1, 1).raw(), GetStockObject(WHITE_BRUSH));
        }
        RestoreDC(dc, saved);
    }

    pub(super) unsafe fn picture_input(
        &self,
        ed: Edit,
        msg: u32,
        wp: usize,
        lp: isize,
    ) -> Option<isize> {
        if self
            .image_drag
            .borrow()
            .as_ref()
            .is_some_and(|drag| drag.hwnd == ed.0)
        {
            match msg {
                WM_MOUSEMOVE | WM_LBUTTONUP => {
                    let pt = coords(lp);
                    let mut drag = self.image_drag.take()?;
                    let scale = self.scale.get();
                    let zoom = self.screen.borrow().current_view().zoom;
                    let r = drag.bounds;
                    let dx = pt.x - drag.start.x;
                    let dy = pt.y - drag.start.y;
                    let delta = if dy.abs() > dx.abs() {
                        (i64::from(dy) * i64::from(r.w) / i64::from(r.h)).clamp(-65536, 65536)
                            as i32
                    } else {
                        dx
                    };
                    let mut client = RECT::default();
                    GetClientRect(ed.0, &mut client);
                    drag.width =
                        (r.w + delta).clamp(scale.px(24), (client.right - r.x).max(scale.px(24)));
                    if msg == WM_LBUTTONUP {
                        ReleaseCapture();
                        if drag.width != r.w && (dx != 0 || dy != 0) {
                            let width = (scale.dip(drag.width) * 100 + zoom / 2) / zoom;
                            queue(self.hwnd, Event::ImageResize(drag.link, width.max(1)));
                        }
                    } else {
                        self.image_drag.replace(Some(drag));
                        SetCursor(LoadCursorW(null_mut(), IDC_SIZENWSE));
                    }
                    InvalidateRect(ed.0, null(), 0);
                    return Some(0);
                }
                WM_CANCELMODE | WM_CAPTURECHANGED => {
                    self.cancel_image_drag();
                    return Some(0);
                }
                _ => (),
            }
        }
        let pics = self.pictures.try_borrow().ok()?;
        if !pics.active(ed) {
            return None;
        }
        match msg {
            WM_PAINT if wp == 0 => {
                drop(pics);
                ed.paint_buffered(false, |_| {});
                return Some(0);
            }
            WM_ERASEBKGND => return Some(1),
            WM_PRINTCLIENT if wp != 0 => {
                let result = DefSubclassProc(ed.0, msg, wp, lp);
                if let Ok(d) = self.screen.try_borrow() {
                    self.draw_pictures(
                        &pics,
                        wp as HDC,
                        d.current_view().zoom,
                        Palette::for_display(&d),
                    );
                }
                return Some(result);
            }
            WM_SETCURSOR | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONUP => (),
            _ => return None,
        }
        let mut pt = coords(lp);
        if msg == WM_SETCURSOR {
            if lp as u16 != HTCLIENT as u16 {
                return None;
            }
            GetCursorPos(&mut pt);
            ScreenToClient(ed.0, &mut pt);
        }
        let scale = self.scale.get();
        let zoom = self.screen.try_borrow().ok()?.current_view().zoom;
        let mut hit = None;
        pics.visit(scale, zoom, |link, r, _, band| {
            if !band.hit(pt.x, pt.y) {
                return false;
            }
            hit = Some((r.hit(pt.x, pt.y).then(|| link.clone()), r));
            true
        });
        drop(pics);
        let (link, bounds) = hit?;
        let resize = link.as_ref().is_some_and(|link| link.offset.is_some())
            && grip(bounds, scale).inset(-3, -3).hit(pt.x, pt.y);
        if msg == WM_SETCURSOR {
            SetCursor(LoadCursorW(
                null_mut(),
                if resize { IDC_SIZENWSE } else { IDC_ARROW },
            ));
            return Some(1);
        }
        // The entire strip is outside the document, including its margins.
        let Some(link) = link else { return Some(0) };
        match msg {
            WM_RBUTTONUP => {
                ClientToScreen(ed.0, &mut pt);
                queue(self.hwnd, Event::ImageMenu(link, pt));
            }
            WM_LBUTTONDOWN if resize => {
                SetCapture(ed.0);
                self.image_drag.replace(Some(Drag {
                    hwnd: ed.0,
                    link,
                    start: pt,
                    bounds,
                    width: bounds.w,
                }));
            }
            _ => (),
        }

        Some(0)
    }
}
