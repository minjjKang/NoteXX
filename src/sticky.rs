//! Sticky window state is separate from the Markdown copies in Pro. Hidden
//! notes keep their contents on disk without retaining a native edit control.
use crate::{
    command::Mode,
    dialog,
    document::{self, wide, Stamp},
    edit::Edit,
    event::{queue, Event},
    font::{self, Font},
    layout::Scale,
    notebook::stickies,
    paint::rgb,
    shell,
    window::session::protect,
};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    mem::size_of,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::EM_SETRECTNP,
            HiDpi::{GetDpiForSystem, GetDpiForWindow},
            Input::KeyboardAndMouse::{SetFocus, VK_N, VK_S, VK_W},
            WindowsAndMessaging::*,
        },
    },
};

const CLASS: *const u16 = w!("NoteXX.Sticky.1");
pub const SAVE_TIMER: usize = 905;
const COLORS: [(&str, u32); 5] = [
    ("노랑", 0xfff2b5),
    ("분홍", 0xffdce5),
    ("민트", 0xd3f4df),
    ("하늘", 0xd7ecff),
    ("보라", 0xe9dfff),
];
const NEW: usize = 1;
const SHOW: usize = 2;
const PIN: usize = 3;
const DELETE: usize = 4;
const COLOR: usize = 10;

pub enum Action {
    New,
    Show,
    Changed,
    Save,
    Hide,
    Delete,
    Pin,
    Color(usize),
    Context(POINT),
}

#[derive(Serialize, Deserialize)]
struct Note {
    text: String,
    pro_stem: Option<String>,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    color: usize,
    pinned: bool,
    hidden: bool,
    #[serde(skip)]
    view: Option<View>,
}

struct View {
    hwnd: HWND,
    edit: Edit,
}

impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}

pub struct Stickies {
    notes: Vec<Note>,
    path: PathBuf,
    resident: HWND,
    blocked: bool,
    dirty: bool,
    timer: bool,
    published: Vec<String>,
}

impl Stickies {
    pub fn new(session: &Path, resident: HWND) -> Self {
        Self {
            path: session.with_file_name("stickies.dat"),
            resident,
            notes: Vec::new(),
            blocked: false,
            dirty: false,
            timer: false,
            published: Vec::new(),
        }
    }

    pub fn restore(&mut self) -> io::Result<()> {
        // Never replace an unreadable archive or a partially restored set.
        self.blocked = true;
        let mut notes: Vec<Note> = match fs::read(&self.path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            bytes => serde_json::from_slice(&protect(&bytes?, false)?)?,
        };
        for note in &mut notes {
            if !note.hidden {
                note.open(false)?;
            }
        }
        self.dirty = notes
            .iter()
            .any(|note| note.pro_stem.is_none() && !note.text.trim().is_empty());
        self.notes = notes;
        self.blocked = false;
        Ok(())
    }

    pub fn take_published(&mut self) -> Vec<String> {
        std::mem::take(&mut self.published)
    }

    pub fn visible(&self) -> bool {
        self.notes.iter().any(|n| n.view.is_some())
    }

    pub fn dirty(&self) -> bool {
        self.dirty
    }

    fn index(&self, hwnd: HWND) -> Option<usize> {
        self.notes
            .iter()
            .position(|n| n.view.as_ref().is_some_and(|v| v.hwnd == hwnd))
    }

    pub fn accelerator(&self, hwnd: HWND, key: u16, alt: bool) -> bool {
        if self.index(hwnd).is_none() {
            return false;
        }
        let action = match key {
            VK_N => Action::New,
            VK_S if !alt => Action::Save,
            VK_W if !alt => Action::Hide,
            _ => return false,
        };
        queue(hwnd, Event::Sticky(action));
        true
    }

    fn changed(&mut self, editing: Option<&str>) -> io::Result<()> {
        self.dirty = true;
        if !self.timer {
            self.timer = unsafe { SetTimer(self.resident, SAVE_TIMER, 1000, None) != 0 };
            if !self.timer {
                return self.flush(editing);
            }
        }
        Ok(())
    }

    fn flush(&mut self, editing: Option<&str>) -> io::Result<()> {
        if self.dirty {
            self.save(None, editing)?;
        }
        Ok(())
    }

    fn save(&mut self, deleted: Option<usize>, editing: Option<&str>) -> io::Result<()> {
        if self.timer {
            unsafe {
                KillTimer(self.resident, SAVE_TIMER);
            }
            self.timer = false;
        }
        let previous = Stamp::of(&self.path)?;
        let root = self.path.parent().unwrap();
        for (i, note) in self.notes.iter_mut().enumerate() {
            if Some(i) == deleted {
                continue;
            }
            let text = note.capture()?;
            let body = text.as_deref().unwrap_or(&note.text);
            let linked = note
                .pro_stem
                .as_deref()
                .filter(|&stem| body == note.text || editing != Some(stem));
            if let Some(stem) = stickies::publish(root, linked, &note.text, body, false)? {
                self.published.push(stem.clone());
                note.pro_stem = Some(stem);
            }
            if let Some(text) = text {
                note.text = text;
            }
        }
        if let Some(i) = deleted {
            let note = &self.notes[i];
            if let Some(stem) = stickies::publish(
                root,
                note.pro_stem.as_deref().filter(|&s| editing != Some(s)),
                &note.text,
                "",
                true,
            )? {
                self.published.push(stem);
            }
        }
        let records: Vec<_> = self
            .notes
            .iter()
            .enumerate()
            .filter_map(|(i, note)| (Some(i) != deleted).then_some(note))
            .collect();
        let data = protect(&serde_json::to_vec(&records)?, true)?;
        fs::create_dir_all(root)?;
        document::store(&self.path, &data, previous)?;
        self.dirty = false;
        Ok(())
    }

    pub fn handle(&mut self, hwnd: HWND, action: Action, editing: Option<&str>) -> io::Result<()> {
        if self.blocked {
            return Err(io::Error::other(
                "기존 스티커 메모를 읽을 수 없어 파일을 그대로 보관합니다.",
            ));
        }
        match action {
            Action::Show => {
                let mut reopened = false;
                for note in &mut self.notes {
                    if !note.has_content()? {
                        continue;
                    }
                    reopened |= note.hidden;
                    note.open(true)?;
                }
                if reopened {
                    self.changed(editing)?;
                }
                return Ok(());
            }
            Action::New => {
                let mut note = Note::blank(self.notes.len())?;
                note.open(true)?;
                self.notes.push(note);
                return self.changed(editing);
            }
            Action::Save => return self.flush(editing),
            _ => (),
        }
        let Some(i) = self.index(hwnd) else {
            return Ok(());
        };
        let note = &mut self.notes[i];
        match action {
            Action::Hide => {
                note.hidden = true;
                if let Err(error) = self.save(None, editing) {
                    self.notes[i].hidden = false;
                    return Err(error);
                }
                self.notes[i].view = None;
            }
            Action::Delete => {
                if dialog::confirm(
                    hwnd,
                    "스티커 메모 삭제",
                    "연결된 Pro 노트도 휴지통으로 이동합니다. Pro에서 따로 수정한 노트는 남습니다.",
                    "삭제",
                ) {
                    self.save(Some(i), editing)?;
                    self.notes.remove(i);
                }
            }
            Action::Context(pt) => {
                dialog::field_context(hwnd, pt, note.view.as_ref().unwrap().edit.0, false);
            }
            Action::Changed => self.changed(editing)?,
            Action::Pin | Action::Color(_) => {
                if let Action::Color(color) = action {
                    note.color = color;
                } else {
                    note.pinned = !note.pinned;
                }
                note.apply_style();
                self.changed(editing)?;
            }
            _ => (),
        }
        Ok(())
    }
}

fn work_area(x: i32, y: i32) -> io::Result<RECT> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(info.rcWork)
}

impl Note {
    fn has_content(&self) -> io::Result<bool> {
        match &self.view {
            Some(view) => Ok(!view.edit.text()?.trim().is_empty()),
            None => Ok(!self.text.trim().is_empty()),
        }
    }

    fn blank(count: usize) -> io::Result<Self> {
        let area = work_area(0, 0)?;
        let scale = Scale(unsafe { GetDpiForSystem() } as i32);
        let offset = scale.px(24 * (1 + (count % 8) as i32));
        let width = scale.px(320);
        Ok(Self {
            x: area.right - width - offset,
            y: area.top + offset,
            width,
            height: scale.px(280),
            text: String::new(),
            pro_stem: None,
            color: 0,
            hidden: false,
            pinned: false,
            view: None,
        })
    }

    fn fit(&mut self, area: RECT, scale: Scale) {
        self.width = self.width.max(scale.px(240)).min(area.right - area.left);
        self.height = self.height.max(scale.px(150)).min(area.bottom - area.top);
        self.x = self.x.clamp(area.left, area.right - self.width);
        self.y = self.y.clamp(area.top, area.bottom - self.height);
    }

    fn capture(&mut self) -> io::Result<Option<String>> {
        let Some(view) = &self.view else {
            return Ok(None);
        };
        let mut r = RECT::default();
        unsafe {
            if IsIconic(view.hwnd) == 0 && GetWindowRect(view.hwnd, &mut r) != 0 {
                self.x = r.left;
                self.y = r.top;
                self.width = r.right - r.left;
                self.height = r.bottom - r.top;
            }
        }
        view.edit.text().map(Some)
    }

    fn open(&mut self, activate: bool) -> io::Result<()> {
        if self.view.is_none() {
            let area = work_area(self.x, self.y)?;
            self.fit(area, Scale(unsafe { GetDpiForSystem() } as i32));
            self.view = Some(View::create(self)?);
            self.apply_style();
        }
        self.hidden = false;
        let hwnd = self.view.as_ref().unwrap().hwnd;
        unsafe {
            ShowWindow(
                hwnd,
                if activate {
                    SW_RESTORE
                } else {
                    SW_SHOWNOACTIVATE
                },
            );
            if activate {
                SetForegroundWindow(hwnd);
            }
        }
        Ok(())
    }

    fn apply_style(&self) {
        let Some(view) = &self.view else {
            return;
        };
        let paper = rgb(COLORS.get(self.color).unwrap_or(&COLORS[0]).1);
        view.edit.palette(false, paper, rgb(0x242424), None);
        unsafe {
            DwmSetWindowAttribute(
                view.hwnd,
                DWMWA_CAPTION_COLOR as u32,
                (&paper as *const u32).cast(),
                4,
            );
            SetWindowPos(
                view.hwnd,
                if self.pinned {
                    HWND_TOPMOST
                } else {
                    HWND_NOTOPMOST
                },
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            let menu = GetMenu(view.hwnd);
            ModifyMenuW(
                menu,
                PIN as u32,
                MF_BYCOMMAND | MF_STRING,
                PIN,
                if self.pinned {
                    w!("항상 위 해제(&P)")
                } else {
                    w!("항상 위(&P)")
                },
            );
            CheckMenuRadioItem(
                GetSubMenu(menu, 1),
                COLOR as u32,
                (COLOR + COLORS.len() - 1) as u32,
                (COLOR + self.color.min(COLORS.len() - 1)) as u32,
                MF_BYCOMMAND,
            );
            DrawMenuBar(view.hwnd);
            arrange(view.hwnd, view.edit.0);
        }
    }
}

impl View {
    fn create(note: &Note) -> io::Result<Self> {
        unsafe {
            let instance = GetModuleHandleW(null());
            let mut class = WNDCLASSW::default();
            if GetClassInfoW(instance, CLASS, &mut class) == 0 {
                class = WNDCLASSW {
                    hInstance: instance,
                    lpszClassName: CLASS,
                    lpfnWndProc: Some(procedure),
                    hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                    hIcon: shell::app_icon(Mode::Light, 32),
                    ..Default::default()
                };
                if RegisterClassW(&class) == 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            let hwnd = CreateWindowExW(
                0,
                CLASS,
                w!("스티커 메모"),
                WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX | WS_CLIPCHILDREN,
                note.x,
                note.y,
                note.width,
                note.height,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            if hwnd.is_null() {
                return Err(io::Error::last_os_error());
            }
            let edit = Edit::plain(hwnd).inspect_err(|_| {
                DestroyWindow(hwnd);
            })?;
            let view = Self { hwnd, edit };
            let menu = CreateMenu();
            if menu.is_null() || SetMenu(hwnd, menu) == 0 {
                DestroyMenu(menu);
                return Err(io::Error::last_os_error());
            }
            let notes = submenu(menu, "메모(&M)")?;
            AppendMenuW(notes, MF_STRING, NEW, w!("새 스티커 메모\tCtrl+N"));
            AppendMenuW(notes, MF_STRING, SHOW, w!("스티커 메모 모두 보기"));
            AppendMenuW(notes, MF_SEPARATOR, 0, null());
            AppendMenuW(notes, MF_STRING, DELETE, w!("메모 삭제..."));
            let colors = submenu(menu, "색상(&C)")?;
            for (i, (name, _)) in COLORS.iter().enumerate() {
                AppendMenuW(colors, MF_STRING, COLOR + i, wide(name).as_ptr());
            }
            AppendMenuW(menu, MF_STRING, PIN, w!("항상 위(&P)"));
            edit.palette(
                false,
                rgb(COLORS[0].1),
                rgb(0x242424),
                Some(Font {
                    face: font::family("맑은 고딕").unwrap(),
                    size: 12,
                    ..Default::default()
                }),
            );
            edit.wrap(true);
            edit.spacing();
            edit.set_source(&note.text)?;
            edit.listen();
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, edit.0 as isize);
            ShowWindow(edit.0, SW_SHOW);
            Ok(view)
        }
    }
}

unsafe fn submenu(menu: HMENU, label: &str) -> io::Result<HMENU> {
    let sub = CreatePopupMenu();
    if sub.is_null() || AppendMenuW(menu, MF_POPUP, sub as usize, wide(label).as_ptr()) == 0 {
        DestroyMenu(sub);
        return Err(io::Error::last_os_error());
    }
    Ok(sub)
}

unsafe fn arrange(hwnd: HWND, edit: HWND) {
    let mut r = RECT::default();
    GetClientRect(hwnd, &mut r);
    MoveWindow(edit, 0, 0, r.right, r.bottom, 0);
    GetClientRect(edit, &mut r);
    let inset = Scale(GetDpiForWindow(hwnd) as i32).px(12);
    InflateRect(&mut r, -inset, -inset);
    SendMessageW(edit, EM_SETRECTNP, 0, (&r as *const RECT) as isize);
    Edit(edit).hide_horizontal_bar();
    InvalidateRect(edit, null(), 1);
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    let edit = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as HWND;
    let send = |action| queue(hwnd, Event::Sticky(action));
    match msg {
        WM_CLOSE => send(Action::Hide),
        WM_SETFOCUS if !edit.is_null() => {
            SetFocus(edit);
        }
        WM_GETMINMAXINFO => {
            let s = Scale(GetDpiForWindow(hwnd) as i32);
            (*(lp as *mut MINMAXINFO)).ptMinTrackSize = POINT {
                x: s.px(240),
                y: s.px(150),
            };
        }
        WM_DPICHANGED => {
            let r = &*(lp as *const RECT);
            SetWindowPos(
                hwnd,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        WM_SIZE | WM_MOVE if !edit.is_null() && IsIconic(hwnd) == 0 => {
            if msg == WM_SIZE {
                arrange(hwnd, edit);
            }
            if IsWindowVisible(hwnd) != 0 {
                send(Action::Changed);
            }
        }
        WM_COMMAND if lp != 0 && (wp >> 16) as u32 == EN_CHANGE => send(Action::Changed),
        WM_COMMAND if lp == 0 => match wp & 0xffff {
            NEW => send(Action::New),
            SHOW => send(Action::Show),
            PIN => send(Action::Pin),
            DELETE => send(Action::Delete),
            id if (COLOR..COLOR + COLORS.len()).contains(&id) => send(Action::Color(id - COLOR)),
            _ => (),
        },
        WM_CONTEXTMENU if wp == edit as usize => {
            let mut pt = POINT {
                x: lp as i16 as i32,
                y: (lp >> 16) as i16 as i32,
            };
            if lp == -1 {
                GetCaretPos(&mut pt);
                ClientToScreen(edit, &mut pt);
            }
            send(Action::Context(pt));
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{edit, notebook::tests::Scratch, window::tests::init_ui};

    #[test]
    fn notes_fit_a_smaller_or_relocated_monitor() {
        let mut note = Note::blank(0).unwrap();
        let screen = RECT {
            left: -800,
            top: 40,
            right: 0,
            bottom: 640,
        };
        note.x = 3000;
        note.y = 2000;
        note.width = 1400;
        note.height = 100;
        note.fit(screen, Scale(144));
        assert_eq!(
            (note.x, note.y, note.width, note.height),
            (-800, 415, 800, 225)
        );
    }

    #[test]
    fn show_all_skips_closed_blank_notes_and_never_creates_one() {
        let data = Scratch::new();
        let mut board = Stickies::new(&data.0.join("session.dat"), null_mut());
        board.handle(null_mut(), Action::Show, None).unwrap();
        assert!(board.notes.is_empty());
        for text in ["", " \t\r\n　"] {
            let mut note = Note::blank(0).unwrap();
            note.hidden = true;
            note.text = text.into();
            board.notes.push(note);
        }
        board.handle(null_mut(), Action::Show, None).unwrap();
        assert_eq!(board.notes.len(), 2);
        assert!(board.notes.iter().all(|note| note.hidden));
        assert!(!board.visible() && !board.dirty());
        board.notes[0].text = "  \r할 일 ".into();
        assert!(board.notes[0].has_content().unwrap());
    }

    #[test]
    fn closed_legacy_stickies_are_published_once_without_showing_windows() {
        let data = Scratch::new();
        let mut board = Stickies::new(&data.0.join("session.dat"), null_mut());
        let old = serde_json::json!([{
            "text": "이전 메모", "hidden": true, "color": 0, "pinned": false,
            "x": 0, "y": 0, "width": 320, "height": 280
        }]);
        fs::write(
            &board.path,
            protect(&serde_json::to_vec(&old).unwrap(), true).unwrap(),
        )
        .unwrap();
        board.restore().unwrap();
        assert!(board.dirty() && !board.visible());
        board.flush(None).unwrap();
        assert_eq!(board.take_published().len(), 1);
        board.restore().unwrap();
        assert!(!board.dirty() && !board.visible());
        let (mut lib, _) = crate::notebook::Library::open(&data.0).unwrap();
        lib.filter("이전 메모");
        assert_eq!(lib.visible.len(), 1);
    }

    #[test]
    fn unreadable_notes_cannot_be_overwritten() {
        let data = Scratch::new();
        let mut board = Stickies::new(&data.0.join("session.dat"), null_mut());
        fs::write(&board.path, b"corrupt").unwrap();
        assert!(board.restore().is_err());
        assert!(board.handle(null_mut(), Action::New, None).is_err());
        assert_eq!(fs::read(board.path).unwrap(), b"corrupt");
    }

    #[test]
    fn hiding_and_deleting_notes_persists_only_after_a_successful_write() {
        let _guard = edit::test_ui();
        init_ui();
        let data = Scratch::new();
        let light = data.0.join("session.dat");
        fs::write(&light, b"unchanged").unwrap();
        let mut board = Stickies::new(&light, null_mut());
        let mut note = Note::blank(0).unwrap();
        let view = View::create(&note).unwrap();
        let hwnd = view.hwnd;
        view.edit.replace("외출 전 💡\r창문 닫기");
        note.view = Some(view);
        note.pinned = true;
        note.color = 2;
        board.notes.push(note);
        let mut other = Note::blank(1).unwrap();
        other.hidden = true;
        other.text = "두 번째".into();
        board.notes.push(other);
        fs::create_dir(&board.path).unwrap();
        assert!(board.handle(hwnd, Action::Hide, None).is_err());
        assert!(board.visible() && !board.notes[0].hidden);
        fs::remove_dir(&board.path).unwrap();
        board.handle(hwnd, Action::Hide, None).unwrap();
        assert!(!board.visible());
        let mut restored = Stickies::new(&light, null_mut());
        restored.restore().unwrap();
        assert_eq!(restored.notes.len(), 2);
        let first = &restored.notes[0];
        assert!(first.hidden && first.pinned && first.color == 2);
        assert_eq!(first.text, "외출 전 💡\r창문 닫기");
        let view = View::create(first).unwrap();
        assert_eq!(view.edit.text().unwrap(), first.text);
        restored.save(Some(0), None).unwrap();
        board.restore().unwrap();
        assert_eq!(board.notes.len(), 1);
        assert_eq!(board.notes[0].text, "두 번째");
        assert_eq!(fs::read(light).unwrap(), b"unchanged");
    }
}
