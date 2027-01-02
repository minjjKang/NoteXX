//! Commands shared by the themed flyout and Windows' accessible menu fallback.
mod flyout;
use crate::{
    command::{Cmd, LibraryCmd as Lib, Menu, Search, View},
    document::wide,
    markdown::Mark,
};
use std::{mem::size_of, ptr::null};
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    UI::{
        Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
        WindowsAndMessaging::*,
    },
};

struct Row {
    cmd: Option<Cmd>,
    name: String,
    key: String,
    mnemonic: Option<char>,
    enabled: bool,
    checked: bool,
}

fn glyph(c: Cmd) -> &'static str {
    match c {
        Cmd::New | Cmd::Library(Lib::NewNote) => "\u{e710}",
        Cmd::OpenPro | Cmd::Show(Menu::Book | Menu::Books) => "\u{e82d}",
        Cmd::CopyToPro | Cmd::Library(Lib::NewBook | Lib::NewChild) => "\u{e82e}",
        Cmd::Show(Menu::Note | Menu::Notes) => "\u{e8a5}",
        Cmd::Show(Menu::Move) | Cmd::Library(Lib::MoveTo(_)) => "\u{e8de}",
        Cmd::Library(Lib::MoveBook { down: false }) => "\u{e74a}",
        Cmd::Library(Lib::MoveBook { down: true }) => "\u{e74b}",
        Cmd::Library(Lib::ToggleBookDivider) => "\u{e738}",
        Cmd::Show(Menu::BookIcon) | Cmd::Library(Lib::BookEmoji) => "\u{e76e}",
        Cmd::Library(Lib::BookColor(None)) => "\u{e82d}",
        Cmd::Library(Lib::Refresh) => "\u{e72c}",
        Cmd::Library(Lib::RenameBook | Lib::RenameNote) => "\u{e70f}",
        Cmd::Library(Lib::TrashNote | Lib::RemoveBook | Lib::OpenTrash) => "\u{e74d}",
        Cmd::Library(Lib::Filter) => "\u{e721}",
        Cmd::Library(Lib::OpenFolder) => "\u{e838}",
        Cmd::Library(Lib::Sidebar) => "\u{e700}",
        Cmd::Detach => "\u{e8a7}",
        Cmd::NewSticky | Cmd::ShowStickies => "\u{e70b}",
        Cmd::NewWindow => "\u{e78b}",
        Cmd::Open => "\u{e838}",
        Cmd::Save => "\u{e74e}",
        Cmd::SaveAs => "\u{e792}",
        Cmd::Close => "\u{e8bb}",
        Cmd::Quit => "\u{e7e8}",
        Cmd::Undo => "\u{e7a7}",
        Cmd::Redo => "\u{e7a6}",
        Cmd::Copy => "\u{e8c8}",
        Cmd::Cut => "\u{e8c6}",
        Cmd::Paste => "\u{e77f}",
        Cmd::Delete => "\u{e74d}",
        Cmd::SelectAll => "\u{e8b3}",
        Cmd::Search(Search::Replace) => "\u{e8ab}",
        Cmd::Search(_) => "\u{e721}",
        Cmd::Find(true) => "\u{e74a}",
        Cmd::Find(false) => "\u{e74b}",
        Cmd::Panel => "\u{e713}",
        Cmd::Zoom(10) => "\u{e8a3}",
        Cmd::Zoom(-10) => "\u{e71f}",
        Cmd::Reopen => "\u{e7c3}",
        Cmd::CloseWindow => "\u{e894}",
        Cmd::View(View::Write) => "\u{e70f}",
        Cmd::View(View::Styled) => "\u{e8d2}",
        Cmd::View(View::Split) => "\u{e8a9}",
        Cmd::View(View::Preview) => "\u{e890}",
        Cmd::Mark(Mark::Bold) => "\u{e8dd}",
        Cmd::Mark(Mark::Italic) => "\u{e8db}",
        Cmd::Mark(Mark::Bullet) => "\u{e8fd}",
        Cmd::Mark(Mark::Task) => "\u{e73a}",
        Cmd::Mark(Mark::Link) => "\u{e71b}",
        Cmd::Mark(Mark::Code) => "\u{e943}",
        Cmd::Show(_) => "\u{e8d2}",
        _ => "",
    }
}

#[derive(Default)]
pub struct Popup {
    rows: Vec<Row>,
    tiles: usize,
    pub bar: Option<Menu>,
}

impl Popup {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn sep(&mut self) {
        self.rows.push(Row {
            cmd: None,
            name: String::new(),
            key: String::new(),
            mnemonic: None,
            enabled: false,
            checked: false,
        });
    }
    pub fn option(&mut self, label: &str, cmd: Cmd, checked: bool, enabled: bool) {
        let (title, shortcut) = label.split_once('\t').unwrap_or((label, ""));
        let key = title
            .split_once("(&")
            .and_then(|(_, t)| t.chars().next())
            .filter(|c| c.is_ascii_alphabetic());
        let name = if let Some(ch) = key {
            title.replace(&format!("(&{ch})"), "")
        } else {
            title.replace("&&", "&")
        };
        self.rows.push(Row {
            cmd: Some(cmd),
            name,
            key: shortcut.to_string(),
            mnemonic: key,
            enabled,
            checked,
        });
    }
    pub fn item(&mut self, label: &str, cmd: Cmd) {
        self.option(label, cmd, false, true);
    }
    pub fn check(&mut self, label: &str, cmd: Cmd, on: bool) {
        self.option(label, cmd, on, true);
    }
    pub fn quick_actions(&mut self) {
        self.tiles = self.rows.len();
    }

    fn shortcut(&self, key: u16, ctrl: bool, shift: bool, alt: bool) -> Option<Cmd> {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        if self.bar.is_some()
            && !shift
            && ((ctrl && !alt && key == VK_Q) || (alt && !ctrl && key == VK_F4))
        {
            return Some(Cmd::CloseWindow);
        }
        let mut label = String::new();
        if ctrl {
            label.push_str("Ctrl+");
        }
        if alt {
            label.push_str("Alt+");
        }
        if shift {
            label.push_str("Shift+");
        }
        match key {
            VK_A..=VK_Z | VK_0..=VK_9 => label.push(key as u8 as char),
            VK_ADD | VK_OEM_PLUS => label.push('+'),
            VK_SUBTRACT | VK_OEM_MINUS => label.push('-'),
            VK_OEM_COMMA => label.push(','),
            VK_DELETE => label.push_str("Del"),
            VK_F3 => label.push_str("F3"),
            VK_F4 => label.push_str("F4"),
            VK_F5 => label.push_str("F5"),
            _ => return None,
        }
        self.rows
            .iter()
            .find(|r| r.enabled && r.key == label)
            .and_then(|r| r.cmd)
    }

    pub fn show(self, owner: HWND, pt: POINT, up: bool, dark: bool) -> Option<Cmd> {
        if !native_accessibility() {
            if let Ok(selected) = flyout::track(&self, owner, pt, up, dark) {
                return selected;
            }
        }
        // Real menu strings let screen readers announce shortcuts and state.
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return None;
            }
            for (i, row) in self.rows.iter().enumerate() {
                if row.cmd.is_none() {
                    AppendMenuW(menu, MF_SEPARATOR, 0, null());
                    continue;
                }
                let flags = if row.enabled { MF_ENABLED } else { MF_GRAYED }
                    | if row.checked { MF_CHECKED } else { 0 };
                let mut title = row.name.replace('&', "&&");
                if let Some(c) = row.mnemonic {
                    title.push_str(&format!(" (&{c})"));
                }
                if !row.key.is_empty() {
                    title.push('\t');
                    title.push_str(&row.key);
                }
                AppendMenuW(menu, flags, i + 1, wide(&title).as_ptr());
            }
            let flags = TPM_RETURNCMD
                | TPM_RIGHTBUTTON
                | TPM_NONOTIFY
                | if up { TPM_BOTTOMALIGN } else { 0 };
            let id = TrackPopupMenu(menu, flags, pt.x, pt.y, 0, owner, null());
            DestroyMenu(menu);
            self.rows
                .get((id as usize).wrapping_sub(1))
                .and_then(|row| row.cmd)
        }
    }
}

fn native_accessibility() -> bool {
    let mut reader = 0i32;
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    unsafe {
        SystemParametersInfoW(SPI_GETSCREENREADER, 0, (&mut reader as *mut i32).cast(), 0);
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            (&mut contrast as *mut HIGHCONTRASTW).cast(),
            0,
        );
    }
    reader != 0 || contrast.dwFlags & HCF_HIGHCONTRASTON != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

    #[test]
    fn close_shortcuts_target_the_window_only_in_menu_bar_popups() {
        let mut menu = Popup::new();
        menu.item("완전히 종료", Cmd::Quit);
        assert_eq!(menu.shortcut(VK_Q, true, false, false), None);
        menu.bar = Some(Menu::Edit);
        assert_eq!(
            menu.shortcut(VK_Q, true, false, false),
            Some(Cmd::CloseWindow)
        );
        assert_eq!(
            menu.shortcut(VK_F4, false, false, true),
            Some(Cmd::CloseWindow)
        );
    }

    #[test]
    fn shortcuts_never_trigger_a_different_mnemonic_or_disabled_action() {
        let mut menu = Popup::new();
        menu.item("창 닫기(&C)\tCtrl+Q", Cmd::CloseWindow);
        menu.item("저장(&S)\tCtrl+S", Cmd::Save);
        menu.item("다른 이름으로 저장(&A)...\tCtrl+Shift+S", Cmd::SaveAs);
        menu.option("잘라내기(&T)\tCtrl+X", Cmd::Cut, false, false);
        assert_eq!(menu.shortcut(VK_X, true, false, false), None);
        assert_eq!(
            menu.shortcut(VK_Q, true, false, false),
            Some(Cmd::CloseWindow)
        );
        assert_eq!(menu.shortcut(VK_S, true, false, false), Some(Cmd::Save));
        assert_eq!(menu.shortcut(VK_S, true, true, false), Some(Cmd::SaveAs));
        menu.rows[3].enabled = true;
        assert_eq!(menu.shortcut(VK_X, true, false, false), Some(Cmd::Cut));
    }
}
