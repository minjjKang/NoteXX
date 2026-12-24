use super::{Canvas, Rect};
use windows_sys::Win32::Graphics::Gdi::*;

// Interpolate COLORREF channels without rounding the thumb position to pixels.
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let channel = |shift: u32| {
        let x = ((a >> shift) & 255) as f32;
        let y = ((b >> shift) & 255) as f32;
        ((x + (y - x) * t).round() as u32) << shift
    };
    channel(0) | channel(8) | channel(16)
}

impl Canvas<'_> {
    pub(super) fn switch(&self, r: Rect, pos: f32, hot: bool, bg: u32) {
        let c = self.colors;
        let radius = r.h as f32 / 2.0;
        let travel = (r.w - r.h) as f32;
        let thumb = travel * pos;
        let size = radius * if hot { 0.7 } else { 0.6 };
        let stroke = radius * 0.1;
        let track = mix(bg, c.accent, pos);
        let edge = mix(c.dim, c.accent, pos);
        let dot = mix(c.dim, c.paper, pos);
        let mut bits = Vec::with_capacity((r.w * r.h) as usize);
        // Pixel coverage from the signed distances to the capsule and circle.
        for row in 0..r.h {
            let y = row as f32 + 0.5 - radius;
            for col in 0..r.w {
                let x = col as f32 + 0.5 - radius;
                let dx = x - x.clamp(0.0, travel);
                let depth = radius + 0.5 - (dx * dx + y * y).sqrt();
                let fill = mix(edge, track, (depth - stroke).clamp(0.0, 1.0));
                let color = mix(bg, fill, depth.clamp(0.0, 1.0));
                let distance = ((x - thumb).powi(2) + y * y).sqrt();
                bits.push(
                    mix(color, dot, (size + 0.5 - distance).clamp(0.0, 1.0)).swap_bytes() >> 8,
                );
            }
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: r.w,
                biHeight: -r.h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            StretchDIBits(
                self.dc,
                r.x,
                r.y,
                r.w,
                r.h,
                0,
                0,
                r.w,
                r.h,
                bits.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
    }
}
