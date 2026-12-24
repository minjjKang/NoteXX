use crate::{
    alias,
    command::{Cmd, Menu, Search, View},
    dialog, edit,
    event::{self, Event},
    font::{Font, MAX_SIZE, MIN_SIZE},
    frame,
    markdown::Mark,
    settings::{Settings, Theme},
    shell::{self, Launch, Resident, UNSAVED},
    window::{session, Window},
};
use std::{
    io,
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::HWND,
    System::Ole::{OleInitialize, OleUninitialize},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub fn run() -> io::Result<()> {
    let launch = Launch::arguments(std::env::args_os().skip(1));
    let Some(resident) = Resident::acquire(&launch)? else {
        return Ok(());
    };
    let com = unsafe { OleInitialize(null()) };
    let result = App::start(resident, launch);
    if com >= 0 {
        unsafe {
            OleUninitialize();
        }
    }
    result
}

struct App {
    windows: Vec<Window>,
    resident: Resident,
    last: HWND,
    prefs: Settings,
    saved: Settings,
    session_file: PathBuf,
    running: bool,
    checking: Option<crate::update::Check>,
}

impl App {
    fn start(mut resident: Resident, launch: Launch) -> io::Result<()> {
        edit::load_library()?;
        frame::register()?;
        let prefs = Settings::load();
        resident.set_tray(prefs.background);
        let mut app = Self {
            windows: Vec::new(),
            resident,
            last: null_mut(),
            prefs,
            saved: prefs,
            session_file: session::path()?,
            running: true,
            checking: None,
        };
        let mut missing = Vec::new();
        match session::load(&app.session_file, prefs) {
            Ok((window, skipped)) => {
                missing = skipped;
                if let Some(w) = window {
                    app.last = w.hwnd();
                    app.windows.push(w);
                    if launch.window {
                        app.show(0);
                    }
                }
            }
            Err(error) => {
                // Keep an unreadable snapshot for recovery; never overwrite it.
                let backup = app.session_file.with_extension(format!(
                    "unreadable-{}-{}",
                    std::process::id(),
                    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
                ));
                if backup.exists() {
                    return Err(error);
                }
                std::fs::rename(&app.session_file, &backup)?;
                dialog::error(
                    null_mut(),
                    format!(
                        "이전 탭을 복원하지 못했습니다. 복원 파일을 보관했습니다.\n{}\n{error}",
                        backup.display()
                    ),
                );
            }
        }
        if app.windows.is_empty()
            && app.resident.tray
            && std::env::var_os("NOTEXX_RESTART_HIDDEN").as_deref()
                == Some(std::ffi::OsStr::new("1"))
            && launch.files.is_empty()
        {
            app.new_window()?;
        } else {
            app.launch(launch)?;
        }
        if !missing.is_empty() {
            let names = missing
                .iter()
                .take(8)
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join("\n");
            dialog::message(
                app.last,
                &format!(
                    "저장된 파일 {}개를 다시 열지 못했습니다.\n\n{names}",
                    missing.len()
                ),
                MB_ICONINFORMATION,
            );
        }
        unsafe {
            SetTimer(app.resident.hwnd, 901, 30000, None);
        }
        while app.running {
            if let Some((hwnd, event)) = event::pop() {
                if let Err(error) = app.process(hwnd, event) {
                    let owner = if app.index(hwnd).is_some() {
                        hwnd
                    } else {
                        app.last
                    };
                    dialog::error(owner, error);
                }
                continue;
            }
            let mut msg = MSG::default();
            let next = unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) };
            if next < 0 {
                return Err(io::Error::last_os_error());
            }
            if next == 0 {
                break;
            }
            if !app.accelerator(&msg) {
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        Ok(())
    }
    fn index(&self, hwnd: HWND) -> Option<usize> {
        self.windows.iter().position(|w| w.hwnd() == hwnd)
    }
    fn recent(&self) -> usize {
        self.index(self.last).unwrap_or(0)
    }
    fn show(&mut self, i: usize) {
        self.last = self.windows[i].hwnd();
        self.windows[i].frame.show();
    }
    fn new_window(&mut self) -> io::Result<usize> {
        let window = Window::new(self.prefs, self.windows.len())?;
        let i = self.windows.len();
        self.last = window.hwnd();
        self.windows.push(window);
        Ok(i)
    }
    fn launch(&mut self, launch: Launch) -> io::Result<()> {
        let visible = self.windows.iter().any(|w| w.frame.visible());
        let new = self.windows.is_empty() || launch.wants_new_window(visible);
        let i = if new {
            self.new_window()?
        } else {
            self.recent()
        };
        if launch.files.is_empty() {
            if !new && launch.tab {
                self.windows[i].blank()?;
            }
            self.show(i);
        } else {
            self.open_files(i, launch.files, launch.window)?;
        }
        self.update_dirty();
        Ok(())
    }
    fn open_files(&mut self, i: usize, files: Vec<PathBuf>, separate: bool) -> io::Result<()> {
        let mut show = i;
        for path in files {
            let opened = self
                .windows
                .iter()
                .enumerate()
                .filter(|(idx, _)| !separate || *idx == i)
                .find_map(|(j, w)| w.path_index(&path).map(|tab| (j, tab)));
            if let Some((j, tab)) = opened {
                self.windows[j].select(tab)?;
                show = j;
                continue;
            }
            if let Err(e) = self.windows[i].open(path.clone()) {
                self.show(i);
                dialog::error(
                    self.windows[i].hwnd(),
                    format!("파일을 열 수 없습니다.\n\n{}\n\n{e}", path.display()),
                );
            }
            show = i;
        }
        self.show(show);
        Ok(())
    }
    fn update_dirty(&self) {
        if !self.running {
            return;
        }
        UNSAVED.set(self.windows.iter().any(Window::dirty));
        unsafe {
            if self.windows.len() == 1 {
                SetTimer(self.resident.hwnd, shell::SESSION_TIMER, 2000, None);
            } else {
                KillTimer(self.resident.hwnd, shell::SESSION_TIMER);
            }
        }
    }
    fn checkpoint(&self, i: usize) -> io::Result<()> {
        session::checkpoint(&self.session_file, &self.windows[i])?;
        if self.windows.len() == 1 {
            UNSAVED.set(false);
        }
        Ok(())
    }
    fn prepare_exit(&mut self, last: usize) -> io::Result<bool> {
        if !session::prepare_exit(&self.session_file, &mut self.windows, last)? {
            return Ok(false);
        }
        self.windows[last].remember_size(&mut self.prefs);
        Ok(true)
    }
    fn persist(&mut self) -> io::Result<()> {
        if self.prefs != self.saved {
            self.prefs.save()?;
            self.saved = self.prefs;
        }
        Ok(())
    }

    fn process(&mut self, hwnd: HWND, event: Event) -> io::Result<()> {
        if hwnd == self.resident.hwnd {
            match event {
                Event::Launch(request) => self.launch(request)?,
                Event::SystemTheme if self.prefs.theme == Theme::System => {
                    let dark = self.prefs.theme.dark();
                    for w in &self.windows {
                        if w.frame.screen.borrow().dark != dark {
                            w.preferences(self.prefs, dark)?;
                        }
                    }
                }
                Event::UpdateTick => {
                    unsafe {
                        SetTimer(hwnd, 901, 86400000, None);
                    }
                    if self.prefs.automatic && self.checking.is_none() {
                        self.checking = crate::update::Check::start(hwnd, false).ok();
                    }
                }
                Event::UpdateReady => self.finish_update()?,
                Event::TaskbarCreated => {
                    self.resident.tray = false;
                    self.resident.set_tray(self.prefs.background);
                    if !self.resident.tray && !self.windows[self.recent()].frame.visible() {
                        self.show(self.recent());
                    }
                }
                Event::SaveSession => {
                    if self.windows.len() == 1 && self.checkpoint(0).is_err() {
                        self.windows[0]
                            .frame
                            .notice("탭 복원용 사본을 저장하지 못했습니다. 파일로 저장해 주세요.");
                    }
                    return Ok(());
                }
                Event::SessionBlocked => {
                    if let Some(i) = self.windows.iter().position(Window::dirty) {
                        self.show(i);
                        dialog::message(self.last,"저장하지 않은 문서가 있습니다. 종료하기 전에 변경 사항을 저장해 주세요.",MB_ICONINFORMATION);
                    }
                }
                Event::Command(cmd) => self.command(self.recent(), cmd)?,
                Event::TrayMenu => {
                    if let Some(cmd) = dialog::tray(hwnd, self.prefs.theme.dark()) {
                        self.command(self.recent(), cmd)?;
                    }
                }
                _ => (),
            }
            self.update_dirty();
            return Ok(());
        }
        let Some(i) = self.index(hwnd) else {
            return Ok(());
        };
        let window = &self.windows[i];
        match event {
            Event::SaveZoom => self.persist()?,
            Event::Activated => self.last = hwnd,
            Event::Content(child) => {
                window.content_changed(child);
                self.update_dirty();
            }
            Event::PreviewClick(pt) => {
                window.toggle_task(pt)?;
                self.update_dirty();
            }
            Event::Cursor => window.status(),
            Event::FieldChanged => {
                window.frame.screen.borrow_mut().notice.clear();
                window.frame.status();
            }
            Event::Scroll => window.scroll(),
            Event::Resized | Event::RefreshPreview => window.render(false)?,
            Event::Files(paths) => {
                self.open_files(i, paths, false)?;
                self.update_dirty();
            }
            Event::Command(cmd @ (Cmd::Zoom(_) | Cmd::ZoomTo(_))) => {
                let next = match cmd {
                    Cmd::Zoom(delta) => self.prefs.zoom + delta,
                    Cmd::ZoomTo(n) => n,
                    _ => unreachable!(),
                }
                .clamp(50, 300);
                if next != self.prefs.zoom {
                    self.prefs.zoom = next;
                    self.windows[i].quick_zoom(next);
                    for (j, w) in self.windows.iter().enumerate() {
                        if i != j {
                            w.quick_zoom(next);
                        }
                    }
                    unsafe {
                        SetTimer(hwnd, 904, 450, None);
                    }
                }
            }
            Event::Command(cmd) => {
                self.command(i, cmd)?;
                self.update_dirty();
            }
            Event::TabMenu(tab, _) if tab >= window.count() => (),
            Event::TabMenu(tab, pt) => {
                self.windows[i].select(tab)?;
                if let Some(cmd) = dialog::tab(
                    hwnd,
                    pt,
                    self.prefs.theme.dark(),
                    self.windows[i].count() > 1,
                ) {
                    event::invoke(hwnd, cmd);
                }
            }
            Event::Context(pt) => {
                let (ed, ro) = window.target();
                if let Some(cmd) = dialog::context(hwnd, pt, ed, ro, self.prefs.theme.dark()) {
                    event::invoke(hwnd, cmd);
                }
            }
            Event::FieldMenu(field, pt)
                if field == window.frame.query || field == window.frame.replacement =>
            {
                let dark = window.frame.screen.borrow().dark;
                dialog::field_context(hwnd, pt, field, dark);
            }
            _ => (),
        }
        Ok(())
    }

    fn command(&mut self, i: usize, cmd: Cmd) -> io::Result<()> {
        let hwnd = self.windows[i].hwnd();
        let frame = &self.windows[i].frame;
        if frame.focus.get().is_some() && !self.windows[i].panel() {
            // Restore keyboard input even when a toolbar action is cancelled
            // or changes a preference without activating a different child.
            frame.focus_body();
            frame.invalidate();
        }
        match cmd {
            Cmd::Reopen => self.show(i),
            Cmd::NewWindow => {
                let j = self.new_window()?;
                self.show(j);
            }
            Cmd::Detach => {
                if self.windows[i].count() > 1 {
                    let offset = self.windows.len();
                    let window = self.windows[i].detach(self.prefs, offset)?;
                    self.windows.push(window);
                    self.show(offset);
                }
            }
            Cmd::New => {
                self.windows[i].blank()?;
                self.show(i);
            }
            Cmd::Open => {
                let files = dialog::open(hwnd)?;
                if !files.is_empty() {
                    self.open_files(i, files, false)?;
                }
            }
            Cmd::CloseWindow => self.close_window(i)?,
            Cmd::CloseTab(_) | Cmd::Close => {
                let idx = if let Cmd::CloseTab(pos) = cmd {
                    pos
                } else {
                    self.windows[i].current()
                };
                if self.windows[i].close_tab(idx)? {
                    self.close_window(i)?;
                }
            }
            Cmd::Quit => {
                if !self.prepare_exit(i)? {
                    return Ok(());
                }
                if let Err(e) = self.persist() {
                    dialog::error(hwnd, e);
                }
                self.running = false;
            }
            Cmd::Show(kind) => {
                let window = &self.windows[i];
                let (target, read_only) = window.target();
                let display = window.frame.screen.borrow().clone();
                let p = window.frame.menu_point(cmd);
                frame.update_hover(Some(cmd));
                let choice = dialog::menu(hwnd, p, kind, &display, target, read_only);
                frame.update_hover(None);
                if let Some(next) = choice {
                    event::invoke(hwnd, next);
                }
            }
            Cmd::Theme(_)
            | Cmd::Wrap
            | Cmd::Background
            | Cmd::FontFamily
            | Cmd::FontStyle
            | Cmd::FontSize
            | Cmd::FontStep(_)
            | Cmd::FontReset => self.change_settings(i, cmd)?,
            Cmd::CheckUpdate => {
                if let Some(check) = self.checking.as_mut() {
                    check.manual = true;
                } else {
                    self.checking = Some(crate::update::Check::start(self.resident.hwnd, true)?);
                }
                for w in &self.windows {
                    w.frame.screen.borrow_mut().checking = true;
                    w.frame.invalidate();
                }
            }
            Cmd::Automatic => self.change_settings(i, cmd)?,
            Cmd::NoteXXAlias => {
                let enable = !alias::notexx_active()?;
                let exe = std::env::current_exe()?;
                let prompt = if enable {
                    format!("Win + R에서 notexx를 다음 경로에 연결할까요?\n\n{}\n\n기존 NoteXX 경로가 있으면 바뀝니다. notepad 연결은 그대로 유지됩니다.",exe.display())
                } else {
                    format!("Win + R에서 notexx 연결을 해제할까요?\n\n{}\n\nMSI를 다시 설치하거나 업데이트하면 다시 등록됩니다.",exe.display())
                };
                if dialog::confirm(hwnd, &prompt) {
                    alias::configure_notexx(enable)?;
                }
                let active = alias::notexx_active()?;
                for w in &self.windows {
                    w.frame.screen.borrow_mut().notexx_alias = active;
                    if w.panel() {
                        w.frame.invalidate();
                    }
                }
            }
            Cmd::Alias => {
                let enable = !alias::active()?;
                let prompt = if enable && alias::legacy_active()? {
                    "이전 버전(여백)의 notepad 연결을 NoteXX로 옮길까요?\n\n현재 사용자의 Win + R 및 같은 이름을 사용하는 일부 앱에 적용됩니다. 이 설정을 끄면 여백을 연결하기 전의 실행 설정으로 복원합니다.\n\n실행 파일을 이동하거나 삭제하기 전에 연결을 꺼 주세요."
                } else if enable {
                    "Win + R에서 notepad를 입력하면 NoteXX를 열도록 연결할까요?\n\n현재 사용자의 App Paths 설정만 변경합니다. 다른 앱에서 같은 이름으로 실행할 때도 적용될 수 있습니다. 기존 설정은 보관하며 이 옵션을 끄면 복원합니다.\n\n실행 파일을 이동하거나 삭제하기 전에 연결을 꺼 주세요."
                } else {
                    "notepad 연결을 해제하고 이전 실행 설정을 복원할까요?"
                };
                if dialog::confirm(hwnd, prompt) {
                    alias::configure(enable)?;
                }
                let on = alias::active()?;
                let legacy = !on && alias::legacy_active().unwrap_or(false);
                for w in &self.windows {
                    {
                        let mut d = w.frame.screen.borrow_mut();
                        d.alias = on;
                        d.legacy_alias = legacy;
                    }
                    if w.panel() {
                        w.frame.invalidate();
                    }
                }
            }
            _ => self.windows[i].edit_command(cmd)?,
        }
        Ok(())
    }

    fn finish_update(&mut self) -> io::Result<()> {
        let Some(check) = self.checking.take() else {
            return Ok(());
        };
        for w in &self.windows {
            w.frame.screen.borrow_mut().checking = false;
            w.frame.invalidate();
        }
        let manual = check.manual;
        if !manual && !self.prefs.automatic {
            return Ok(());
        }
        let result = check.result();
        let owner = self.windows[self.recent()].hwnd();
        let Some((tag, hash)) = result.split_once(' ') else {
            if manual {
                dialog::message(
                    owner,
                    if result == "current" {
                        "최신 버전입니다."
                    } else {
                        "업데이트를 확인하지 못했습니다. 네트워크 또는 GitHub 릴리스를 확인하세요."
                    },
                    MB_OK,
                );
            }
            return Ok(());
        };
        let version = tag.trim_start_matches('v');
        if !version.chars().all(|c| c.is_ascii_digit() || c == '.')
            || hash.len() != 64
            || !hash.bytes().all(|c| c.is_ascii_hexdigit())
        {
            return Ok(());
        }
        let installed = std::env::var_os("LOCALAPPDATA")
            .map(|d| PathBuf::from(d).join(r"Programs\NoteXX\NoteXX.exe"));
        let silent = !manual
            && installed.is_some()
            && installed == std::env::current_exe().ok()
            && self
                .windows
                .iter()
                .all(|w| w.empty_session() && !w.frame.visible());
        let last = self.recent();
        if !silent {
            self.show(last);
            if !dialog::confirm(owner,&format!("NoteXX {version} 업데이트를 설치할까요?\n\n열린 창을 닫고 MSI 패키지를 설치한 뒤 다시 시작합니다. 현재 창의 탭은 다시 열립니다. 다른 창의 변경 사항은 저장 여부를 묻습니다.")){return Ok(())}
        }
        if !self.prepare_exit(last)? {
            return Ok(());
        }
        self.persist()?;
        crate::update::install(version, hash, silent)?;
        self.running = false;
        Ok(())
    }
    fn close_window(&mut self, i: usize) -> io::Result<()> {
        let last = self.windows.len() == 1;
        if last && self.prefs.background {
            self.resident.set_tray(true);
            if self.resident.tray {
                self.checkpoint(i)?;
                let window = &self.windows[i];
                if window.panel() {
                    window.toggle_panel()?;
                }
                window.remember_size(&mut self.prefs);
                let hwnd = window.hwnd();
                if let Err(e) = self.persist() {
                    dialog::error(hwnd, e);
                }
                unsafe {
                    ShowWindow(hwnd, SW_HIDE);
                }
                return Ok(());
            }
        }
        if last {
            self.checkpoint(i)?;
            self.windows[i].remember_size(&mut self.prefs);
            if let Err(e) = self.persist() {
                dialog::error(self.windows[i].hwnd(), e);
            }
            self.running = false;
        } else {
            if !self.windows[i].confirm_all()? {
                return Ok(());
            }
            self.windows.remove(i);
            self.show(self.windows.len() - 1);
        }
        Ok(())
    }
    fn change_settings(&mut self, i: usize, cmd: Cmd) -> io::Result<()> {
        match cmd {
            Cmd::FontFamily | Cmd::FontStyle | Cmd::FontSize => {
                let frame = &self.windows[i].frame;
                let Some(font) = dialog::font_choice(
                    frame.hwnd,
                    frame.menu_point(cmd),
                    cmd,
                    self.prefs.font,
                    self.prefs.theme.dark(),
                ) else {
                    return Ok(());
                };
                self.prefs.font = font;
            }
            Cmd::FontStep(delta) => {
                self.prefs.font.size = self
                    .prefs
                    .font
                    .size
                    .saturating_add_signed(delta)
                    .clamp(MIN_SIZE, MAX_SIZE);
            }
            Cmd::FontReset => self.prefs.font = Font::default(),
            Cmd::Theme(theme) => self.prefs.theme = theme,
            Cmd::Automatic => self.prefs.automatic = !self.prefs.automatic,
            Cmd::Wrap => self.prefs.wrap = !self.prefs.wrap,
            Cmd::Background => {
                let enable = !self.prefs.background;
                self.resident.set_tray(enable);
                if enable && !self.resident.tray {
                    return Err(io::Error::other("알림 영역 아이콘을 만들지 못했습니다."));
                }
                self.prefs.background = enable;
            }

            _ => return Ok(()),
        }
        let dark = self.prefs.theme.dark();
        for w in &self.windows {
            w.preferences(self.prefs, dark)?;
        }
        self.persist()
    }
}

impl App {
    fn accelerator(&self, msg: &MSG) -> bool {
        if !matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN | WM_MOUSEWHEEL) {
            return false;
        }
        let hwnd = unsafe { GetAncestor(msg.hwnd, GA_ROOT) };
        let Some(i) = self.index(hwnd) else {
            return false;
        };
        let w = &self.windows[i];
        let f = &w.frame;
        let down = |key: u16| unsafe { GetKeyState(key as i32) < 0 };
        let (ctrl, alt, shift) = (down(VK_CONTROL), down(VK_MENU), down(VK_SHIFT));
        let send = |cmd| {
            event::invoke(hwnd, cmd);
            true
        };
        if msg.message == WM_MOUSEWHEEL {
            if ctrl && !w.panel() {
                let delta = (msg.wParam >> 16) as i16;
                let total = f.wheel.get() + i32::from(delta);
                // A wheel detent is 120 units, for a ten percentage point change.
                // Precision wheels can update before the first full detent.
                f.wheel.set(total % 12);
                return total.abs() < 12 || send(Cmd::Zoom(total / 12));
            }
            return false;
        }
        let key = msg.wParam as u16;
        let field = msg.hwnd == f.query || msg.hwnd == f.replacement;
        let panel = w.panel();
        if key == VK_F6 {
            if f.focus.get().is_some() && !panel {
                f.focus_body();
                f.invalidate();
            } else {
                f.navigate(shift);
            }
            return true;
        }
        if let Some(cmd) = f.focus.get() {
            match key {
                VK_RETURN | VK_SPACE => return send(cmd),
                VK_TAB | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN if !ctrl => {
                    f.navigate(shift || matches!(key, VK_LEFT | VK_UP));
                    return true;
                }
                VK_ESCAPE => {
                    f.focus_body();
                    f.invalidate();
                    return true;
                }
                _ => (),
            }
        }
        if ctrl && !alt {
            match key {
                VK_1..=VK_9 if !shift => return send(Cmd::Tab((key - VK_1) as usize)),
                VK_NUMPAD1..=VK_NUMPAD9 if !shift => {
                    return send(Cmd::Tab((key - VK_NUMPAD1) as usize))
                }
                VK_Q => return send(Cmd::Quit),
                VK_T => return send(Cmd::New),
                VK_N => return send(Cmd::NewWindow),
                VK_M if shift && !panel && w.count() > 1 => return send(Cmd::Detach),
                VK_O => return send(Cmd::Open),
                VK_TAB => return send(Cmd::Cycle(shift)),
                VK_OEM_COMMA => return send(Cmd::Panel),

                VK_W => return send(Cmd::Close),
                _ => (),
            }
        }
        if panel {
            return match key {
                VK_ESCAPE => send(Cmd::Back),
                VK_TAB | VK_RIGHT | VK_DOWN | VK_LEFT | VK_UP => {
                    f.navigate(shift || matches!(key, VK_LEFT | VK_UP));
                    true
                }
                _ => false,
            };
        }
        if ctrl && !alt {
            let cmd = match key {
                VK_S if shift => Cmd::SaveAs,
                VK_S => Cmd::Save,
                VK_L if shift => Cmd::View(View::Styled),
                VK_E if shift => Cmd::View(View::Write),
                VK_P if shift => Cmd::View(View::Split),
                VK_P => Cmd::View(if w.view() == View::Preview {
                    View::Write
                } else {
                    View::Preview
                }),
                VK_F => Cmd::Search(Search::Find),
                VK_H => Cmd::Search(Search::Replace),
                VK_0 | VK_NUMPAD0 => Cmd::ZoomTo(100),
                VK_ADD | VK_OEM_PLUS => Cmd::Zoom(10),
                VK_SUBTRACT | VK_OEM_MINUS => Cmd::Zoom(-10),
                _ if field => return false,
                VK_V => Cmd::Paste,
                VK_B => Cmd::Mark(Mark::Bold),
                VK_I => Cmd::Mark(Mark::Italic),
                VK_E => Cmd::Mark(Mark::Code),
                VK_K => Cmd::Mark(Mark::Link),
                VK_X if shift => Cmd::Mark(Mark::Strike),
                VK_Z if shift => Cmd::Redo,
                VK_Z => Cmd::Undo,
                VK_Y => Cmd::Redo,
                VK_A => Cmd::SelectAll,
                _ => return false,
            };
            return send(cmd);
        }
        if alt && !ctrl {
            let cmd = match key {
                VK_F => Cmd::Show(Menu::File),
                VK_E => Cmd::Show(Menu::Edit),
                VK_V => Cmd::Show(Menu::View),
                VK_Z => Cmd::Wrap,
                _ => return false,
            };
            return send(cmd);
        }
        match key {
            VK_INSERT if shift && !field => send(Cmd::Paste),
            VK_ESCAPE if w.search() != Search::Closed => send(Cmd::Search(Search::Closed)),
            VK_ESCAPE if w.view() != View::Write => send(Cmd::View(View::Write)),
            VK_RETURN if field && msg.hwnd == f.replacement => send(Cmd::ReplaceOne),
            VK_RETURN if field => send(Cmd::Find(shift)),
            VK_F3 => send(Cmd::Find(shift)),
            VK_TAB if field => {
                w.field_tab();
                true
            }
            _ => false,
        }
    }
}
