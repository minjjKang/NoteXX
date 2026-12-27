use std::cell::Cell;

#[cfg(any(windows, test))]
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accent {
    #[default]
    System,
    NoteXX,
    Custom,
}

// All colors here are sRGB 0xRRGGBB. Convert to COLORREF only at the Win32 boundary.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Colors {
    pub accent: u32,
    pub soft: u32,
}

const DEFAULT: [Colors; 2] = [
    Colors {
        accent: 0x006f7b,
        soft: 0xdaf1f3,
    },
    Colors {
        accent: 0x74dce0,
        soft: 0x183f46,
    },
];

// All windows and popups share the UI thread. Avoid querying the OS on each paint.
thread_local! {
    static COLORS: Cell<[Colors; 2]> = const { Cell::new(DEFAULT) };
}

pub fn colors(dark: bool) -> Colors {
    COLORS.get()[dark as usize]
}

#[cfg(windows)]
pub fn refresh_system() -> bool {
    let next = system_colors().map_or(DEFAULT, |[light, dark]| {
        [adapt(light, false), adapt(dark, true)]
    });
    COLORS.replace(next) != next
}

#[cfg(any(windows, test))]
pub fn resolve(mode: Accent, custom: u32, dark: bool) -> Colors {
    match mode {
        Accent::NoteXX => DEFAULT[dark as usize],
        Accent::System => colors(dark),
        Accent::Custom => adapt(custom, dark),
    }
}

#[cfg(windows)]
fn system_colors() -> Option<[u32; 2]> {
    use windows::UI::ViewManagement::{UIColorType, UISettings};
    let settings = UISettings::new().ok()?;
    let read = |kind| {
        let c = settings.GetColorValue(kind).ok()?;
        Some(u32::from_be_bytes([0, c.R, c.G, c.B]))
    };
    Some([
        read(UIColorType::AccentDark1)?,
        read(UIColorType::AccentLight1)?,
    ])
}

#[cfg(any(windows, test))]
fn blend(from: u32, to: u32, percent: u32) -> u32 {
    [0, 8, 16].into_iter().fold(0, |rgb, shift| {
        let a = (from >> shift) & 255;
        let b = (to >> shift) & 255;
        rgb | (((a * (100 - percent) + b * percent + 50) / 100) << shift)
    })
}

#[cfg(any(windows, test))]
fn luminance(rgb: u32) -> f64 {
    let linear = |shift: u32| {
        let v = ((rgb >> shift) & 255) as f64 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0)
}

#[cfg(any(windows, test))]
fn contrast(a: u32, b: u32) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(any(windows, test))]
fn adapt(input: u32, dark: bool) -> Colors {
    let (paper, ink, selected) = if dark {
        (0x202124, 0xffffff, 0x43494f)
    } else {
        (0xffffff, 0, 0xdde4e9)
    };
    for amount in (0..=100).step_by(2) {
        let accent = blend(input, ink, amount);
        let soft = blend(paper, accent, 14);
        if contrast(accent, selected) >= 4.5 && contrast(accent, soft) >= 4.5 {
            return Colors { accent, soft };
        }
    }
    DEFAULT[dark as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accent_stays_legible_on_both_themes() {
        for input in [0, 0xffffff, 0xffff00, 0x0000ff, 0xff00ff, 0x888888] {
            for dark in [false, true] {
                let Colors { accent, soft } = adapt(input, dark);
                assert!(contrast(accent, soft) >= 4.5);
                assert!(contrast(accent, if dark { 0x202124 } else { 0xffffff }) >= 4.5);
            }
        }
    }

    #[test]
    fn resolving_custom_colors_does_not_change_other_windows() {
        let system = colors(false);
        assert_eq!(resolve(Accent::Custom, 0x820022, false).accent, 0x820022);
        assert_eq!(resolve(Accent::NoteXX, 0, false), DEFAULT[0]);
        assert_eq!(colors(false), system);
    }

    #[cfg(windows)]
    #[test]
    fn windows_returns_system_shades() {
        unsafe {
            use windows_sys::Win32::System::Ole::{OleInitialize, OleUninitialize};
            let result = OleInitialize(std::ptr::null());
            let pair = system_colors();
            if result >= 0 {
                OleUninitialize();
            }
            assert!(pair.is_some());
        }
    }
}
