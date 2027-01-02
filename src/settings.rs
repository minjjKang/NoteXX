use crate::accent::Accent;
use crate::command::Mode;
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
pub struct ViewSettings {
    pub theme: Theme,
    pub accent: Accent,
    pub custom_color: u32,
    pub font: Font,
    pub wrap: bool,
    pub zoom: i32,
}

impl Default for ViewSettings {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            accent: Accent::System,
            custom_color: 0x006f7b,
            font: Font::default(),
            wrap: true,
            zoom: 100,
        }
    }
}

impl ViewSettings {
    fn set(&mut self, name: &str, value: &str) {
        match name {
            "theme" => {
                self.theme = match value.trim() {
                    "dark" => Theme::Dark,
                    "light" => Theme::Light,
                    _ => Theme::System,
                }
            }
            "accent" => {
                self.accent = match value.trim() {
                    "notexx" => Accent::NoteXX,
                    "custom" => Accent::Custom,
                    _ => Accent::System,
                }
            }
            "custom_color" => {
                let hex = value.trim();
                if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                    self.custom_color = u32::from_str_radix(hex, 16).unwrap();
                }
            }
            "font" => {
                if let Some(face) = font::family(value) {
                    self.font.face = face;
                }
            }
            "size" => {
                self.font.size = value
                    .parse::<i32>()
                    .unwrap_or(self.font.size as i32)
                    .clamp(MIN_SIZE as i32, MAX_SIZE as i32) as u8
            }
            "style" => {
                self.font.style = Style::ALL
                    .get(value.parse::<usize>().unwrap_or(0))
                    .copied()
                    .unwrap_or_default()
            }
            "zoom" => self.zoom = value.parse::<i32>().unwrap_or(100).clamp(50, 300),
            "wrap" => self.wrap = value.parse().unwrap_or(true),
            _ => (),
        }
    }
    fn serialize(self, prefix: &str) -> String {
        format!(
            "{prefix}theme={}\n{prefix}accent={}\n{prefix}custom_color={:06X}\n{prefix}font={}\n{prefix}size={}\n{prefix}style={}\n{prefix}wrap={}\n{prefix}zoom={}\n",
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
            self.wrap,
            self.zoom,
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub light: ViewSettings,
    pub pro: ViewSettings,
    pub background: bool,
    pub automatic: bool,
    pub date_format: [u8; 96],
    pub hide_markdown: bool,
    pub width: i32,
    pub height: i32,
    pub pro_width: i32,
    pub pro_height: i32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            light: ViewSettings::default(),
            pro: ViewSettings::default(),
            background: true,
            automatic: true,
            date_format: [0; 96],
            hide_markdown: false,
            width: 1040,
            height: 710,
            pro_width: 1280,
            pro_height: 800,
        }
    }
}

impl Settings {
    pub fn date_format(&self) -> &str {
        std::str::from_utf8(&self.date_format)
            .unwrap()
            .trim_end_matches('\0')
    }
    pub fn set_date_format(&mut self, value: &str) -> io::Result<()> {
        if !value.is_empty() {
            crate::date_time::render(value, [0; 6]).map_err(io::Error::other)?;
        }
        self.date_format.fill(0);
        self.date_format[..value.len()].copy_from_slice(value.as_bytes());
        Ok(())
    }

    pub fn view(&self, mode: Mode) -> ViewSettings {
        match mode {
            Mode::Light => self.light,
            Mode::Pro => self.pro,
        }
    }
    pub fn update_view(&mut self, target: Option<Mode>, apply: impl Fn(&mut ViewSettings)) {
        if target != Some(Mode::Pro) {
            apply(&mut self.light);
        }
        if target != Some(Mode::Light) {
            apply(&mut self.pro);
        }
    }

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
                "date_format" => {
                    let _ = cfg.set_date_format(value);
                }
                "automatic" => cfg.automatic = value.parse().unwrap_or(true),
                "hide_markdown" => cfg.hide_markdown = value == "true",
                "background" => cfg.background = value.parse().unwrap_or(true),
                "width" => cfg.width = number(cfg.width, 500, 8192),
                "height" => cfg.height = number(cfg.height, 320, 8192),
                "pro_width" => cfg.pro_width = number(cfg.pro_width, 500, 8192),
                "pro_height" => cfg.pro_height = number(cfg.pro_height, 330, 8192),
                key => cfg.light.set(key, value),
            }
        }
        // Older files have only the shared, unprefixed values.
        cfg.pro = cfg.light;
        for (key, value) in ini.lines().filter_map(|s| s.split_once('=')) {
            if let Some(key) = key.trim().strip_prefix("pro_") {
                cfg.pro.set(key, value);
            }
        }
        cfg
    }
    fn serialize(self) -> String {
        format!(
            "{}{}date_format={}\nautomatic={}\nbackground={}\nhide_markdown={}\nwidth={}\nheight={}\npro_width={}\npro_height={}\n",
            self.light.serialize(""), self.pro.serialize("pro_"), self.date_format(),
            self.automatic, self.background, self.hide_markdown,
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
    fn date_format_round_trips_and_invalid_entries_use_system_default() {
        let mut cfg = Settings::default();
        cfg.set_date_format("YYYY년 MM월 DD일").unwrap();
        assert_eq!(Settings::parse(&cfg.serialize()), cfg);
        assert_eq!(Settings::parse("date_format=bad").date_format(), "");
    }
    #[test]
    fn legacy_view_settings_split_and_round_trip_without_overwriting_other_options() {
        let mut cfg = Settings::parse(
            "theme=dark\naccent=custom\ncustom_color=123456\nsize=17\nwrap=false\n",
        );
        assert_eq!(cfg.light, cfg.pro);
        assert!(!cfg.hide_markdown);
        cfg.hide_markdown = true;
        cfg.update_view(Some(Mode::Light), |v| v.theme = Theme::Light);
        cfg.update_view(Some(Mode::Pro), |v| {
            v.custom_color = 0x654321;
            v.font.size = 22;
        });
        cfg.update_view(None, |v| v.wrap = true);
        assert!(cfg.light.wrap && cfg.pro.wrap);
        assert_eq!(cfg.light.theme, Theme::Light);
        assert_eq!(cfg.pro.theme, Theme::Dark);
        assert_eq!(cfg.light.custom_color, 0x123456);
        assert_eq!(cfg.light.font.size, 17);
        assert_eq!(cfg.pro.font.size, 22);
        assert_eq!(Settings::parse(&cfg.serialize()), cfg);
    }

    #[test]
    fn font_store_roundtrip_and_bad_values() {
        let cfg = Settings::parse("automatic=false\nfont=맑은 고딕\nsize=16\nstyle=3\n");
        assert_eq!(cfg.light.font.name(), "맑은 고딕");
        assert_eq!(cfg.light.font.size, 16);
        assert_eq!(cfg.light.font.style, Style::BoldItalic);
        assert_eq!(Settings::parse(&cfg.serialize()), cfg);
        let cfg = Settings::parse("font=@굴림\nsize=9999\nstyle=100\n");
        assert_eq!(cfg.light.font.name(), "Consolas");
        assert_eq!(cfg.light.font.size, MAX_SIZE);
        assert_eq!(cfg.light.font.style, Style::Regular);
    }
    #[test]
    fn accent_is_independent_of_theme() {
        assert_eq!(Settings::parse("theme=dark").light.accent, Accent::System);
        assert_eq!(
            Settings::parse("accent=bad\ncustom_color=1234567"),
            Settings::default()
        );
        for accent in [Accent::System, Accent::NoteXX, Accent::Custom] {
            let cfg = Settings {
                light: ViewSettings {
                    accent,
                    custom_color: 0x0012ab,
                    theme: Theme::Dark,
                    ..Default::default()
                },
                ..Settings::default()
            };
            assert_eq!(Settings::parse(&cfg.serialize()), cfg);
        }
    }
    #[test]
    fn legacy_zoom_is_shared_until_each_mode_saves_its_own_value() {
        let mut cfg = Settings::parse("zoom=125\n");
        assert_eq!((cfg.light.zoom, cfg.pro.zoom), (125, 125));
        cfg.pro.zoom = 160;
        assert_eq!(Settings::parse(&cfg.serialize()), cfg);
        assert_eq!(Settings::parse("pro_zoom=350\nzoom=80").pro.zoom, 300);
    }

    #[test]
    fn safe_defaults_and_limits() {
        let config =
            Settings::parse("background=false\ntheme=dark\nzoom=-30\nwidth=aas\nheight=24000\n");
        assert_eq!(config.light.zoom, 50);
        assert_eq!(config.height, 8192);
        assert_eq!(config.width, Settings::default().width);
        assert!(!config.background);
        assert_eq!(config.light.theme, Theme::Dark);
        assert_eq!(Settings::parse(&config.serialize()), config);
        assert!(Settings::default().background);
    }
}
