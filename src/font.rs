//! Fonts are resolved locally. Enumerate families only when the picker opens.
#[cfg(windows)]
use std::ptr::null_mut;
#[cfg(windows)]
use windows_sys::Win32::Graphics::Gdi::*;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Style {
    #[default]
    Regular,
    Bold,
    Italic,
    BoldItalic,
}
impl Style {
    pub const ALL: [Self; 4] = [Self::Regular, Self::Bold, Self::Italic, Self::BoldItalic];
    #[cfg(windows)]
    pub fn name(self) -> &'static str {
        match self {
            Self::Regular => "보통",
            Self::Bold => "굵게",
            Self::Italic => "기울임꼴",
            Self::BoldItalic => "굵은 기울임꼴",
        }
    }
    pub fn bold(self) -> bool {
        matches!(self, Self::Bold | Self::BoldItalic)
    }
    pub fn italic(self) -> bool {
        matches!(self, Self::Italic | Self::BoldItalic)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Font {
    pub face: [u16; 32],
    pub size: u8,
    pub style: Style,
}

impl Default for Font {
    fn default() -> Self {
        Self {
            face: family("Consolas").unwrap(),
            size: 13,
            style: Style::Regular,
        }
    }
}

pub const MIN_SIZE: u8 = 8;
pub const MAX_SIZE: u8 = 72;

pub fn family(name: &str) -> Option<[u16; 32]> {
    let name = name.trim();
    if name.is_empty() || name.starts_with('@') || name.chars().any(char::is_control) {
        return None;
    }
    let mut out = [0; 32];
    for (i, ch) in name.encode_utf16().enumerate() {
        if i == out.len() - 1 {
            return None;
        }
        out[i] = ch;
    }
    Some(out)
}

fn read_name(buf: &[u16]) -> String {
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

impl Font {
    pub fn name(self) -> String {
        read_name(&self.face)
    }

    // RTF stores font sizes in half-points. Use the same rounding in Rich Edit.
    pub fn heading_half_points(self, level: u8) -> i32 {
        (self.size as i32 * 2 * (18 - level as i32) + 5) / 10
    }
    #[cfg(windows)]
    pub fn sample(self, dpi: i32) -> HFONT {
        let spec = LOGFONTW {
            lfFaceName: self.face,
            lfHeight: -((self.size as i32 * dpi + 36) / 72),
            lfWeight: if self.style.bold() { 700 } else { 400 },
            lfItalic: self.style.italic() as u8,
            lfCharSet: DEFAULT_CHARSET,
            lfQuality: CLEARTYPE_QUALITY,
            ..Default::default()
        };
        unsafe { CreateFontIndirectW(&spec) }
    }
}

#[cfg(windows)]
pub fn installed() -> Vec<String> {
    unsafe extern "system" fn collect(
        entry: *const LOGFONTW,
        _: *const TEXTMETRICW,
        _: u32,
        data: isize,
    ) -> i32 {
        let spec = &*entry;
        let name = read_name(&spec.lfFaceName);
        if spec.lfCharSet != SYMBOL_CHARSET && family(&name).is_some() {
            (*(data as *mut Vec<String>)).push(name);
        }
        1
    }
    let mut names = vec![Font::default().name()];
    let filter = LOGFONTW {
        lfCharSet: DEFAULT_CHARSET,
        ..Default::default()
    };
    unsafe {
        let dc = GetDC(null_mut());
        if !dc.is_null() {
            EnumFontFamiliesExW(
                dc,
                &filter,
                Some(collect),
                (&mut names as *mut Vec<String>) as isize,
                0,
            );
            ReleaseDC(null_mut(), dc);
        }
    }
    let preferred = [
        "Consolas",
        "맑은 고딕",
        "Malgun Gothic",
        "D2Coding",
        "Cascadia Mono",
        "Cascadia Code",
        "Segoe UI",
        "굴림",
        "돋움",
        "바탕",
        "Courier New",
    ];
    names.sort_by_cached_key(|name| {
        (
            preferred
                .iter()
                .position(|s| name.eq_ignore_ascii_case(s))
                .unwrap_or(preferred.len()),
            name.to_lowercase(),
        )
    });
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

#[cfg(all(windows, test))]
mod tests {
    use super::*;

    #[test]
    fn families_fit_windows_and_settings() {
        for bad in ["", "@굴림", "fake\nzoom=40", "zero\0end", &"📓".repeat(16)] {
            assert!(family(bad).is_none());
        }
        let names = installed();
        assert_eq!(names[0], "Consolas");
        assert!(names.len() > 1);
        for name in names {
            assert_eq!(read_name(&family(&name).unwrap()), name);
        }
    }
}
