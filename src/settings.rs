use crate::accent::Accent;
use crate::document::{self, Stamp};
use crate::font::{self, Font, Style, MAX_SIZE, MIN_SIZE};
use std::{env, fs, io, path::PathBuf};
use windows_sys::{core::w, Win32::System::Registry::*};

#[derive(Default, Debug, PartialEq, Eq, Clone, Copy)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

impl Theme {
    pub fn dark(self) -> bool {
        match self {
            Self::Light => false,
            Self::Dark => true,
            Self::System => unsafe {
                let mut mode: u32 = 1;
                let mut size = 4;
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
                    w!("AppsUseLightTheme"),
                    RRF_RT_REG_DWORD,
                    std::ptr::null_mut(),
                    (&mut mode as *mut u32).cast(),
                    &mut size,
                ) == 0
                    && mode == 0
            },
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::System => "system",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub theme: Theme,
    pub accent: Accent,
    pub custom_color: u32,
    pub font: Font,
    pub background: bool,
    pub automatic: bool,
    pub wrap: bool,
    pub zoom: i32,
    pub width: i32,
    pub height: i32,
    pub pro_width: i32,
    pub pro_height: i32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            accent: Accent::System,
            custom_color: 0x006f7b,
            font: Font::default(),
            background: true,
            automatic: true,
            wrap: true,
            zoom: 100,
            width: 1040,
            height: 710,
            pro_width: 1280,
            pro_height: 800,
        }
    }
}

impl Settings {
    fn path() -> io::Result<PathBuf> {
        let local = env::var_os("LOCALAPPDATA")
            .ok_or_else(|| io::Error::other("LOCALAPPDATA를 찾을 수 없습니다."))?;
        Ok(PathBuf::from(local).join("NoteXX").join("settings.ini"))
    }
    pub fn load() -> Self {
        Self::path()
            .and_then(|path| match fs::read_to_string(&path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    // Read the former app's preferences once. Only NoteXX writes
                    // to the new folder. Never transfer a shell alias here.
                    let local = path.parent().and_then(|p| p.parent()).ok_or(e)?;
                    fs::read_to_string(local.join("Yeobaek").join("settings.ini"))
                }
                result => result,
            })
            .map(|s| Self::parse(&s))
            .unwrap_or_default()
    }
    fn parse(ini: &str) -> Self {
        let mut cfg = Self::default();
        for (name, value) in ini.lines().filter_map(|s| s.split_once('=')) {
            let number =
                |fallback: i32, min, max| value.parse::<i32>().unwrap_or(fallback).clamp(min, max);
            match name.trim() {
                "theme" => {
                    cfg.theme = match value.trim() {
                        "dark" => Theme::Dark,
                        "light" => Theme::Light,
                        _ => Theme::System,
                    }
                }
                "accent" => {
                    cfg.accent = match value.trim() {
                        "notexx" => Accent::NoteXX,
                        "custom" => Accent::Custom,
                        _ => Accent::System,
                    }
                }
                "custom_color" => {
                    let hex = value.trim();
                    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                        cfg.custom_color = u32::from_str_radix(hex, 16).unwrap();
                    }
                }
                "automatic" => cfg.automatic = value.parse().unwrap_or(true),
                "background" => cfg.background = value.parse().unwrap_or(true),
                "font" => {
                    if let Some(face) = font::family(value) {
                        cfg.font.face = face;
                    }
                }
                "size" => {
                    cfg.font.size =
                        number(cfg.font.size as i32, MIN_SIZE as i32, MAX_SIZE as i32) as u8
                }
                "style" => {
                    cfg.font.style = Style::ALL
                        .get(value.parse::<usize>().unwrap_or(0))
                        .copied()
                        .unwrap_or_default()
                }
                "wrap" => cfg.wrap = value.parse().unwrap_or(true),
                "zoom" => cfg.zoom = number(100, 50, 300),
                "width" => cfg.width = number(cfg.width, 500, 8192),
                "height" => cfg.height = number(cfg.height, 320, 8192),
                "pro_width" => cfg.pro_width = number(cfg.pro_width, 500, 8192),
                "pro_height" => cfg.pro_height = number(cfg.pro_height, 330, 8192),
                _ => (),
            }
        }
        cfg
    }
    fn serialize(self) -> String {
        format!(
            "theme={}\naccent={}\ncustom_color={:06X}\nfont={}\nsize={}\nstyle={}\nautomatic={}\nbackground={}\nwrap={}\nzoom={}\nwidth={}\nheight={}\npro_width={}\npro_height={}\n",
            self.theme.name(),
            match self.accent {
                Accent::System => "system",
                Accent::NoteXX => "notexx",
                Accent::Custom => "custom",
            },
            self.custom_color,
            self.font.name(),
            self.font.size,
            self.font.style as u8,
            self.automatic,
            self.background,
            self.wrap,
            self.zoom,
            self.width,
            self.height,
            self.pro_width,
            self.pro_height
        )
    }
    pub fn save(self) -> io::Result<()> {
        let path = Self::path()?;
        fs::create_dir_all(path.parent().unwrap())?;
        document::store(&path, self.serialize().as_bytes(), Stamp::of(&path)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn font_store_roundtrip_and_bad_values() {
        let cfg = Settings::parse("automatic=false\nfont=맑은 고딕\nsize=16\nstyle=3\n");
        assert_eq!(cfg.font.name(), "맑은 고딕");
        assert_eq!(cfg.font.size, 16);
        assert_eq!(cfg.font.style, Style::BoldItalic);
        assert_eq!(Settings::parse(&cfg.serialize()), cfg);
        let cfg = Settings::parse("font=@굴림\nsize=9999\nstyle=100\n");
        assert_eq!(cfg.font.name(), "Consolas");
        assert_eq!(cfg.font.size, MAX_SIZE);
        assert_eq!(cfg.font.style, Style::Regular);
    }
    #[test]
    fn accent_is_independent_of_theme() {
        assert_eq!(Settings::parse("theme=dark").accent, Accent::System);
        assert_eq!(
            Settings::parse("accent=bad\ncustom_color=1234567"),
            Settings::default()
        );
        for accent in [Accent::System, Accent::NoteXX, Accent::Custom] {
            let cfg = Settings {
                accent,
                custom_color: 0x0012ab,
                theme: Theme::Dark,
                ..Settings::default()
            };
            assert_eq!(Settings::parse(&cfg.serialize()), cfg);
        }
    }
    #[test]
    fn safe_defaults_and_limits() {
        let config =
            Settings::parse("background=false\ntheme=dark\nzoom=-30\nwidth=aas\nheight=24000\n");
        assert_eq!(config.zoom, 50);
        assert_eq!(config.height, 8192);
        assert_eq!(config.width, Settings::default().width);
        assert!(!config.background);
        assert_eq!(config.theme, Theme::Dark);
        assert_eq!(Settings::parse(&config.serialize()), config);
        assert!(Settings::default().background);
    }
}
