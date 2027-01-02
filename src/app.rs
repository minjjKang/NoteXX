use crate::{
    accent::{self, Accent},
    alias,
    command::{Cmd, LibraryCmd as Lib, Menu, Mode, Search, View},
    dialog, edit,
    event::{self, Event},
    font::{Font, MAX_SIZE, MIN_SIZE},
    frame,
    layout::TabTarget,
    markdown::Mark,
    settings::Settings,
    shell::{self, Launch, Resident, UNSAVED},
    sticky::{Action as StickyAction, Stickies},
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
    if std::env::var_os("NOTEXX_UPDATE_FAILED").as_deref() == Some(std::ffi::OsStr::new("1")) {
        return Err(io::Error::other(
            "업데이트하지 못했습니다. NoteXX를 다시 열고 시도해 주세요.",
        ));
    }
    let launch = Launch::arguments(std::env::args_os().skip(1));
    let Some(resident) = Resident::acquire(&launch)? else {
        return Ok(());
    };
    let com = unsafe { OleInitialize(null()) };
    let result = App::start(resident, launch, com >= 0);
    if com >= 0 {
        unsafe {
            OleUninitialize();
        }
    }
    result
}

struct App {
    windows: Vec<Window>,
    stickies: Stickies,
    resident: Resident,
    last: HWND,
    last_light: HWND,
    light_checkpointed: bool,
    session_save: event::SaveThrottle,
    prefs: Settings,
    saved: Settings,
    session_file: PathBuf,
    running: bool,
    checking: Option<crate::update::Check>,
}

impl App {
    fn new(resident: Resident, prefs: Settings, session_file: PathBuf) -> Self {
        Self {
            windows: Vec::new(),
            stickies: Stickies::new(&session_file, resident.hwnd),
            resident,
            last: null_mut(),
            last_light: null_mut(),
            light_checkpointed: false,
            session_save: Default::default(),
            prefs,
            saved: prefs,
            session_file,
            running: true,
            checking: None,
        }
    }

    fn start(mut resident: Resident, launch: Launch, ole_ready: bool) -> io::Result<()> {
        edit::load_library()?;
        frame::register()?;
        let prefs = Settings::load();
        accent::refresh_system();
        resident.set_tray(prefs.background);
        let mut app = Self::new(resident, prefs, session::path()?);
        let hidden = launch.mode == Mode::Light
            && launch.files.is_empty()
            && app.resident.tray
            && std::env::var_os("NOTEXX_RESTART_HIDDEN").as_deref()
                == Some(std::ffi::OsStr::new("1"));
        if hidden {
            if app.restore_light()?.is_none() {
                app.new_window()?;
            }
            app.light_checkpointed = true;
        } else {
            app.launch(launch)?;
        }
        if let Err(error) = app.stickies.restore() {
            dialog::error(
                app.last,
                format!("스티커 메모를 열 수 없어 기존 파일을 그대로 보관합니다.\n{error}"),
            );
        }
        if let Err(error) = app.flush_stickies() {
            dialog::error(app.last, error);
        }
        // Only the resident instance registers tasks. Shell policy or an
        // unavailable Explorer must not prevent opening documents.
        if ole_ready {
            if let Ok(exe) = std::env::current_exe() {
                for mode in [Mode::Light, Mode::Pro] {
                    let _ = shell::jump_list::register(&exe, mode);
                }
            }
        }
        unsafe {
            SetTimer(app.resident.hwnd, 901, 30000, None);
        }
        while app.running {
            if let Some((hwnd, event)) = event::pop() {
                if let Err(error) = app.process(hwnd, event) {
                    let owner =
                        if hwnd != app.resident.hwnd && unsafe { IsWindowVisible(hwnd) } != 0 {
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
    fn recent_light(&self) -> Option<usize> {
        self.index(self.last_light)
            .filter(|&i| self.windows[i].mode() == Mode::Light)
            .or_else(|| self.windows.iter().rposition(|w| w.mode() == Mode::Light))
    }
    fn sole_light(&self) -> Option<usize> {
        let mut indices = self
            .windows
            .iter()
            .enumerate()
            .filter(|(_, w)| w.mode() == Mode::Light);
        let (i, _) = indices.next()?;
        indices.next().is_none().then_some(i)
    }
    fn activated(&mut self, i: usize) {
        let w = &self.windows[i];
        self.last = w.hwnd();
        if w.mode() == Mode::Light {
            self.last_light = self.last;
        }
    }
    fn show(&mut self, i: usize) {
        self.activated(i);
        self.windows[i].frame.show();
    }
    fn push(&mut self, window: Window) -> usize {
        let i = self.windows.len();
        self.windows.push(window);
        self.activated(i);
        i
    }
    fn new_window(&mut self) -> io::Result<usize> {
        let window = Window::new(self.prefs, self.windows.len())?;
        Ok(self.push(window))
    }

    // Defer session I/O until a Light window is actually requested. A Pro-only
    // launch must neither open nor overwrite a previous Light recovery file.
    fn restore_light(&mut self) -> io::Result<Option<usize>> {
        if let Some(i) = self.recent_light() {
            return Ok(Some(i));
        }
        let (restored, missing) = match session::load(&self.session_file, self.prefs) {
            Ok(result) => result,
            Err(error) => {
                let backup = self.session_file.with_extension(format!(
                    "unreadable-{}-{}",
                    std::process::id(),
                    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
                ));
                if backup.exists() {
                    return Err(error);
                }
                std::fs::rename(&self.session_file, &backup)?;
                dialog::error(
                    self.last,
                    format!(
                        "이전 탭을 복원하지 못했습니다. 복원 파일을 보관했습니다.\n{}\n{error}",
                        backup.display()
                    ),
                );
                return Ok(None);
            }
        };
        if !missing.is_empty() {
            let names = missing
                .iter()
                .take(8)
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join("\n");
            dialog::message(
                self.last,
                &format!(
                    "저장된 파일 {}개를 다시 열지 못했습니다.\n\n{names}",
                    missing.len()
                ),
                MB_ICONINFORMATION,
            );
        }
        Ok(restored.map(|w| self.push(w)))
    }

    fn pro_window(&mut self) -> io::Result<usize> {
        if let Some(i) = self.windows.iter().position(|w| w.mode() == Mode::Pro) {
            return Ok(i);
        }
        let data = self
            .session_file
            .parent()
            .ok_or_else(|| io::Error::other("노트북 경로를 찾을 수 없습니다."))?;
        let window = Window::new_pro(self.prefs, self.windows.len(), data)?;
        Ok(self.push(window))
    }

    fn launch(&mut self, launch: Launch) -> io::Result<()> {
        let i = if launch.mode == Mode::Pro {
            self.pro_window()?
        } else {
            let existing = self.restore_light()?;
            let visible = self
                .windows
                .iter()
                .any(|w| w.mode() == Mode::Light && w.frame.visible());
            match existing {
                Some(i) if !launch.wants_new_window(visible) => {
                    if launch.tab && launch.files.is_empty() {
                        self.windows[i].blank()?;
                    }
                    i
                }
                Some(i) => {
                    if !visible {
                        self.show(i);
                    }
                    self.new_window()?
                }
                None => self.new_window()?,
            }
        };
        if launch.files.is_empty() {
            self.show(i);
        } else {
            self.open_files(i, launch.files, launch.window)?;
        }
        self.update_dirty(launch.mode);
        Ok(())
    }
    fn open_files(&mut self, i: usize, files: Vec<PathBuf>, separate: bool) -> io::Result<()> {
        let mut show = i;
        let mode = self.windows[i].mode();
        if mode == Mode::Pro {
            self.show(i);
        }
        for path in files {
            let opened = self
                .windows
                .iter()
                .enumerate()
                .filter(|(idx, w)| {
                    mode == Mode::Light && w.mode() == Mode::Light && (!separate || *idx == i)
                })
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
    fn unprotected_window(&self) -> Option<usize> {
        self.windows
            .iter()
            .position(|w| (w.mode() == Mode::Pro || !self.light_checkpointed) && w.dirty())
    }
    fn refresh_unsaved(&self) {
        UNSAVED.set(self.stickies.dirty() || self.unprotected_window().is_some());
    }
    fn update_dirty(&mut self, source: Mode) {
        if !self.running {
            return;
        }
        // Editing a Pro note must never postpone or invalidate a Light snapshot.
        if source == Mode::Light {
            self.light_checkpointed = false;
            unsafe {
                if self.sole_light().is_some() {
                    SetTimer(
                        self.resident.hwnd,
                        shell::SESSION_TIMER,
                        self.session_save.delay_ms(2000),
                        None,
                    );
                } else {
                    KillTimer(self.resident.hwnd, shell::SESSION_TIMER);
                }
            }
        }
        self.refresh_unsaved();
    }
    fn checkpoint(&mut self, i: usize) -> io::Result<()> {
        session::checkpoint(&self.session_file, &self.windows[i])?;
        self.light_checkpointed = true;
        self.refresh_unsaved();
        Ok(())
    }
    fn prepare_exit(&mut self) -> io::Result<bool> {
        self.flush_stickies()?;
        self.refresh_unsaved();
        let light = self.recent_light();
        if !session::prepare_exit(&self.session_file, &mut self.windows, light)? {
            return Ok(false);
        }
        if let Some(i) = light {
            self.windows[i].remember_size(&mut self.prefs);
        }
        if let Some(w) = self.windows.iter().find(|w| w.mode() == Mode::Pro) {
            w.remember_size(&mut self.prefs);
        }
        Ok(true)
    }
    fn persist(&mut self) -> io::Result<()> {
        if self.prefs != self.saved {
            self.prefs.save()?;
            self.saved = self.prefs;
        }
        Ok(())
    }

    fn resident_command(&mut self, cmd: Cmd) -> io::Result<()> {
        match cmd {
            Cmd::OpenPro => self.launch(Launch {
                mode: Mode::Pro,
                ..Default::default()
            }),
            _ => self.command(self.recent(), cmd),
        }
    }

    fn flush_stickies(&mut self) -> io::Result<()> {
        if self.stickies.dirty() {
            self.sticky_action(self.resident.hwnd, StickyAction::Save)?;
        }
        Ok(())
    }

    fn sticky_action(&mut self, hwnd: HWND, action: StickyAction) -> io::Result<()> {
        let editing = self.windows.iter().find_map(Window::editing_sticky);
        let result = self.stickies.handle(hwnd, action, editing);
        let stems = self.stickies.take_published();
        if !stems.is_empty() {
            if let Some(pro) = self.windows.iter_mut().find(|w| w.mode() == Mode::Pro) {
                if pro.refresh_stickies(&stems).is_err() {
                    pro.frame.notice("스티커 메모 목록을 새로 고쳐 주세요.");
                }
            }
        }
        self.refresh_unsaved();
        result.map_err(|e| {
            io::Error::other(format!("스티커 메모 작업을 완료할 수 없습니다.\n{e}"))
        })?;
        if !self.resident.tray
            && !self.stickies.visible()
            && self.windows.iter().all(|w| !w.frame.visible())
        {
            self.running = false;
        }
        Ok(())
    }

    fn process(&mut self, hwnd: HWND, event: Event) -> io::Result<()> {
        if let Event::Sticky(action) = event {
            return self.sticky_action(hwnd, action);
        }
        if hwnd == self.resident.hwnd {
            match event {
                Event::Launch(request) => self.launch(request)?,
                Event::SystemTheme => {
                    let changed = accent::refresh_system();
                    for w in &self.windows {
                        let view = self.prefs.view(w.mode());
                        let dark = view.theme.dark();
                        if (changed && view.accent == Accent::System)
                            || w.frame.screen.borrow().dark != dark
                        {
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
                    if let Some(i) = self.sole_light().filter(|_| !self.light_checkpointed) {
                        if self.checkpoint(i).is_err() {
                            self.windows[i].frame.notice(
                                "탭 복원용 사본을 저장하지 못했습니다. 파일로 저장해 주세요.",
                            );
                        }
                        if !self.windows[i].empty_session() {
                            self.session_save.attempted();
                        }
                    }
                    return Ok(());
                }
                Event::SessionBlocked => {
                    self.flush_stickies()?;
                    self.refresh_unsaved();
                    if let Some(i) = self.unprotected_window() {
                        self.show(i);
                        dialog::message(self.last,"저장하지 않은 문서가 있습니다. 종료하기 전에 변경 사항을 저장해 주세요.",MB_ICONINFORMATION);
                    }
                }
                Event::Command(cmd) => self.resident_command(cmd)?,
                Event::TrayMenu => {
                    if let Some(cmd) = dialog::tray(hwnd, self.prefs.light.theme.dark()) {
                        self.resident_command(cmd)?;
                    }
                }
                _ => (),
            }
            return Ok(());
        }
        let Some(i) = self.index(hwnd) else {
            return Ok(());
        };
        let window = &self.windows[i];
        let mode = window.mode();
        match event {
            Event::SaveZoom => self.persist()?,
            Event::Activated => self.activated(i),
            Event::SaveNote => {
                self.windows[i].autosave();
                self.update_dirty(mode);
            }
            Event::CommitTitle => self.windows[i].commit_title()?,
            Event::CommitBookName if mode == Mode::Pro => {
                self.windows[i].commit_book_name()?;
                self.update_dirty(mode);
            }
            Event::FilterChanged => self.windows[i].filter_changed(),
            Event::LibraryMenu(action, pt) if window.mode() == Mode::Pro => {
                if self.windows[i].select_library_item(action)? {
                    let kind = if matches!(action, Lib::Book(_)) {
                        Menu::Book
                    } else {
                        Menu::Note
                    };
                    let w = &self.windows[i];
                    let d = w.frame.screen.borrow().clone();
                    if let Some(cmd) = dialog::menu(hwnd, pt, kind, &d, w.source(), false) {
                        event::invoke(hwnd, cmd);
                    }
                }
                self.update_dirty(mode);
            }
            Event::DropNote {
                row,
                book,
                revision,
            } if mode == Mode::Pro => {
                self.windows[i].drop_note(row, book, revision)?;
                self.update_dirty(mode);
            }
            Event::Content(child) => {
                window.content_changed(child);
                self.update_dirty(mode);
            }
            Event::PreviewClick(pt) => {
                window.toggle_task(pt)?;
                self.update_dirty(mode);
            }
            Event::Cursor => window.cursor_changed(),
            Event::ImageMenu(link, pt) => {
                let dark = window.frame.screen.borrow().dark;
                let reset = link.offset.is_some() && link.uri.contains("#width=");
                match dialog::image_menu(hwnd, pt, dark, reset) {
                    Some(dialog::ImageAction::Copy) => link.copy(hwnd)?,
                    Some(dialog::ImageAction::OpenFolder) => link.open_folder()?,
                    Some(dialog::ImageAction::Reset) => {
                        window.resize_image(&link, None)?;
                        self.update_dirty(mode);
                    }
                    None => (),
                }
            }
            Event::ImageResize(link, width) => {
                window.resize_image(&link, Some(width))?;
                self.update_dirty(mode);
            }
            Event::FieldChanged => {
                window.frame.screen.borrow_mut().notice.clear();
                window.frame.status();
            }
            Event::Scroll => window.scroll(),
            Event::Resized => window.resized()?,
            Event::RefreshPreview => window.render(false)?,
            Event::Files(paths) => {
                self.open_files(i, paths, false)?;
                self.update_dirty(mode);
            }
            Event::Command(cmd @ (Cmd::Zoom(_) | Cmd::ZoomTo(_))) => {
                let zoom = self.prefs.view(mode).zoom;
                let next = match cmd {
                    Cmd::Zoom(delta) => zoom + delta,
                    Cmd::ZoomTo(n) => n,
                    _ => unreachable!(),
                }
                .clamp(50, 300);
                if next != zoom {
                    self.prefs.update_view(Some(mode), |v| v.zoom = next);
                    self.windows[i].quick_zoom(next);
                    for (j, w) in self.windows.iter().enumerate() {
                        if i != j && w.mode() == mode {
                            w.quick_zoom(next);
                        }
                    }
                    unsafe {
                        SetTimer(hwnd, 904, 450, None);
                    }
                }
            }
            Event::Command(cmd) => {
                let closing_sole_light =
                    matches!(cmd, Cmd::Close | Cmd::CloseTab(_) | Cmd::CloseWindow)
                        && self.sole_light() == Some(i);
                self.command(i, cmd)?;
                // Closing to the tray already committed the snapshot synchronously.
                let hidden = closing_sole_light
                    && self
                        .index(hwnd)
                        .is_some_and(|j| !self.windows[j].frame.visible());
                if mode == Mode::Pro || (cmd.changes_light_session() && !hidden) {
                    self.update_dirty(mode);
                }
            }
            Event::DropTab {
                editor,
                window,
                target,
            } if mode == Mode::Light => {
                self.drop_tab(i, editor, window, target)?;
            }
            Event::TabMenu(tab, _) if window.mode() == Mode::Pro || tab >= window.count() => (),
            Event::TabMenu(tab, pt) => {
                self.windows[i].select(tab)?;
                if let Some(cmd) = dialog::tab(
                    hwnd,
                    pt,
                    self.prefs.light.theme.dark(),
                    self.windows[i].count() > 1,
                ) {
                    event::invoke(hwnd, cmd);
                }
            }
            Event::Context(pt) => {
                let (ed, ro) = window.target();
                if let Some(cmd) = dialog::context(
                    hwnd,
                    pt,
                    ed,
                    ro,
                    self.prefs.view(window.mode()).theme.dark(),
                    window.mode(),
                ) {
                    event::invoke(hwnd, cmd);
                }
            }
            Event::FieldMenu(field, pt) if window.frame.is_field(field) => {
                let dark = window.frame.screen.borrow().dark;
                dialog::field_context(hwnd, pt, field, dark);
            }
            _ => (),
        }
        Ok(())
    }

    fn drop_tab(
        &mut self,
        i: usize,
        editor: HWND,
        window: HWND,
        target: TabTarget,
    ) -> io::Result<()> {
        // The message loop may have processed other requests since mouse-down.
        let Some(from) = self.windows[i].editor_index(editor) else {
            return Ok(());
        };
        let Some(mut j) = self.index(window) else {
            return Ok(());
        };
        if target == TabTarget::OpenPro {
            j = self.pro_window()?;
        }
        if i == j {
            if let TabTarget::Insert(slot) = target {
                let to = slot - usize::from(slot > from);
                self.command(i, Cmd::MoveTab(from, to))?;
                self.update_dirty(Mode::Light);
            }
            return Ok(());
        }
        let pro = self.windows[j].mode() == Mode::Pro;
        if pro {
            // Any save conflict belongs to Pro, including a previously hidden window.
            self.show(j);
        }
        let (left, right) = self.windows.split_at_mut(i.max(j));
        let (source, destination) = if i < j {
            (&mut left[i], &mut right[0])
        } else {
            (&mut right[0], &mut left[j])
        };
        let result = source.transfer_tab(from, destination, target);
        if matches!(result, Ok(true)) {
            if !pro {
                self.show(j);
            }
            self.update_dirty(Mode::Light);
        } else if pro {
            // Pro may have saved its previous note before the drop failed.
            self.update_dirty(Mode::Pro);
        }
        result.map(|_| ())
    }

    fn command(&mut self, i: usize, cmd: Cmd) -> io::Result<()> {
        let mode = self.windows[i].mode();
        if !cmd.allowed(mode) || (cmd.needs_document() && !self.windows[i].has_document()) {
            return Ok(());
        }
        let hwnd = self.windows[i].hwnd();
        let frame = &self.windows[i].frame;
        if frame.focus.get().is_some() && !self.windows[i].panel() {
            // Restore keyboard input even when a toolbar action is cancelled
            // or changes a preference without activating a different child.
            frame.focus_body();
            frame.invalidate();
        }
        match cmd {
            Cmd::NewSticky => self.sticky_action(hwnd, StickyAction::New)?,
            Cmd::ShowStickies => self.sticky_action(hwnd, StickyAction::Show)?,
            Cmd::Reopen => self.show(i),
            Cmd::NewWindow => self.launch(Launch {
                window: self.recent_light().is_some(),
                ..Default::default()
            })?,
            Cmd::OpenPro => {
                let pro = self.pro_window()?;
                if self.windows[i].empty_session() {
                    self.close_window(i, Some(self.windows[pro].hwnd()))?;
                    self.update_dirty(Mode::Light);
                } else {
                    self.show(pro);
                    self.update_dirty(Mode::Pro);
                }
            }
            Cmd::CopyToPro => {
                let (title, text) = self.windows[i].note_copy()?;
                let j = self.pro_window()?;
                self.show(j);
                self.windows[j].copy_into_book(&title, &text)?;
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
                let files = dialog::open(hwnd, mode)?;
                if !files.is_empty() {
                    self.open_files(i, files, false)?;
                }
            }
            Cmd::CloseWindow => self.close_window(i, None)?,
            Cmd::Close if mode == Mode::Pro => {
                if self.windows[i].panel() {
                    self.windows[i].toggle_panel()?;
                } else {
                    self.close_window(i, None)?;
                }
            }
            Cmd::CloseTab(_) | Cmd::Close => {
                let idx = if let Cmd::CloseTab(pos) = cmd {
                    pos
                } else {
                    self.windows[i].current()
                };
                if self.windows[i].close_tab(idx)? {
                    self.close_window(i, None)?;
                }
            }
            Cmd::Quit => {
                if !self.prepare_exit()? {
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
            Cmd::ViewTarget(_)
            | Cmd::Theme(_)
            | Cmd::Accent(_)
            | Cmd::Wrap
            | Cmd::HideMarkdown
            | Cmd::DateFormat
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
            Cmd::FileAssociations => {
                let selected = frame.screen.borrow().extensions;
                if crate::associations::configure(hwnd, selected)? {
                    for window in &self.windows {
                        window.frame.screen.borrow_mut().extensions = selected;
                        window.frame.invalidate();
                    }
                }
            }
            Cmd::NoteXXAlias => {
                let enable = !alias::notexx_active()?;
                let exe = std::env::current_exe()?;
                let prompt = if enable {
                    format!("Win + R에서 notexx를 다음 경로에 연결할까요?\n\n{}\n\n기존 NoteXX 경로가 있으면 바뀝니다. notepad 연결은 그대로 유지됩니다.",exe.display())
                } else {
                    format!("Win + R에서 notexx 연결을 해제할까요?\n\n{}\n\nMSI를 다시 설치하거나 업데이트하면 다시 등록됩니다.",exe.display())
                };
                if dialog::confirm(hwnd, "NoteXX 연결", &prompt, "적용") {
                    alias::configure_notexx(enable)?;
                }
                let active = alias::notexx_active()?;
                for w in &self.windows {
                    let old = w.frame.screen.borrow().notexx_alias;
                    w.frame.screen.borrow_mut().notexx_alias = active;
                    w.frame.animate_switch(cmd, old);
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
                if dialog::confirm(hwnd, "메모장 연결", prompt, "적용") {
                    alias::configure(enable)?;
                }
                let on = alias::active()?;
                let legacy = !on && alias::legacy_active().unwrap_or(false);
                for w in &self.windows {
                    let old;
                    {
                        let mut d = w.frame.screen.borrow_mut();
                        old = d.alias;
                        d.alias = on;
                        d.legacy_alias = legacy;
                    }
                    w.frame.animate_switch(cmd, old);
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
        let owner = self.windows[self.recent()].hwnd();
        let release = match check.result() {
            Ok(Some(release)) => release,
            result => {
                if manual {
                    let message = result.err().unwrap_or_else(|| "최신 버전입니다.".into());
                    dialog::message(owner, &message, MB_OK);
                }
                return Ok(());
            }
        };
        let version = &release.version;
        let hash = &release.sha256;
        let installed = std::env::var_os("LOCALAPPDATA")
            .map(|d| PathBuf::from(d).join(r"Programs\NoteXX\NoteXX.exe"));
        let silent = !manual
            && !self.stickies.visible()
            && installed.is_some()
            && installed == std::env::current_exe().ok()
            && self
                .windows
                .iter()
                .all(|w| w.empty_session() && !w.frame.visible());
        let last = self.recent();
        if !silent {
            self.show(last);
            if !dialog::confirm(owner,"NoteXX 업데이트",&format!("NoteXX {version} 업데이트를 설치할까요?\n\n열린 창을 닫고 MSI 패키지를 설치한 뒤 다시 시작합니다. Pro 노트를 저장하고 마지막 Light 창의 탭을 복원합니다. 다른 Light 창의 변경 사항은 저장 여부를 묻습니다."),"설치"){return Ok(())}
        }
        if !self.prepare_exit()? {
            return Ok(());
        }
        self.persist()?;
        crate::update::install(version, hash, silent)?;
        self.running = false;
        Ok(())
    }
    fn close_window(&mut self, i: usize, activate: Option<HWND>) -> io::Result<()> {
        let last = self.windows.len() == 1;
        let light_session = self.sole_light() == Some(i);
        if light_session {
            self.checkpoint(i)?;
        } else if !self.windows[i].confirm_all()? {
            return Ok(());
        }
        let window = &self.windows[i];
        let hwnd = window.hwnd();
        if light_session || window.mode() == Mode::Pro {
            window.remember_size(&mut self.prefs);
            if let Err(e) = self.persist() {
                dialog::error(hwnd, e);
            }
        }
        if last {
            if self.prefs.background {
                self.resident.set_tray(true);
            }
            if self.resident.tray || self.stickies.visible() {
                if self.windows[i].panel() {
                    self.windows[i].toggle_panel()?;
                }
                unsafe {
                    ShowWindow(hwnd, SW_HIDE);
                }
                return Ok(());
            }
        }
        if last {
            self.flush_stickies()?;
            self.running = false;
        } else {
            self.windows.remove(i);
            if let Some(j) = activate.and_then(|hwnd| self.index(hwnd)) {
                self.show(j);
            } else if let Some(j) = self.windows.iter().rposition(|w| w.frame.visible()) {
                self.show(j);
            } else if !self.resident.tray {
                self.show(self.windows.len() - 1);
            } else {
                self.activated(self.windows.len() - 1);
            }
        }
        Ok(())
    }
    fn change_settings(&mut self, i: usize, cmd: Cmd) -> io::Result<()> {
        let window = &self.windows[i];
        let frame = &window.frame;
        let d = frame.screen.borrow();
        let target = if d.panel {
            d.view_target
        } else {
            Some(window.mode())
        };
        let view = self.prefs.view(target.unwrap_or(window.mode()));
        let dark = d.dark;
        drop(d);
        match cmd {
            Cmd::ViewTarget(target) => {
                let mut d = frame.screen.borrow_mut();
                d.view_target = target;
                d.motion = None;
                drop(d);
                frame.invalidate();
                return Ok(());
            }
            Cmd::FontFamily | Cmd::FontStyle | Cmd::FontSize => {
                let Some(font) =
                    dialog::font_choice(frame.hwnd, frame.menu_point(cmd), cmd, view.font, dark)
                else {
                    return Ok(());
                };
                self.prefs.update_view(target, |v| match cmd {
                    Cmd::FontFamily => v.font.face = font.face,
                    Cmd::FontStyle => v.font.style = font.style,
                    _ => v.font.size = font.size,
                });
            }
            Cmd::FontStep(delta) => {
                let size = view
                    .font
                    .size
                    .saturating_add_signed(delta)
                    .clamp(MIN_SIZE, MAX_SIZE);
                self.prefs.update_view(target, |v| v.font.size = size);
            }
            Cmd::FontReset => self.prefs.update_view(target, |v| v.font = Font::default()),
            Cmd::Theme(theme) => self.prefs.update_view(target, |v| v.theme = theme),
            Cmd::Accent(mode) => {
                let custom = if mode == Accent::Custom {
                    let Some(color) = dialog::choose_color(frame.hwnd, view.custom_color)? else {
                        return Ok(());
                    };
                    Some(color)
                } else {
                    None
                };
                self.prefs.update_view(target, |v| {
                    v.accent = mode;
                    if let Some(color) = custom {
                        v.custom_color = color;
                    }
                });
            }
            Cmd::DateFormat => {
                let Some(pattern) = dialog::date_format(frame.hwnd, self.prefs.date_format())?
                else {
                    return Ok(());
                };
                self.prefs.set_date_format(&pattern)?;
            }
            Cmd::Automatic => self.prefs.automatic = !self.prefs.automatic,
            Cmd::Wrap => self.prefs.update_view(target, |v| v.wrap = !view.wrap),
            Cmd::HideMarkdown => self.prefs.hide_markdown = !self.prefs.hide_markdown,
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
        for w in &self.windows {
            let dark = self.prefs.view(w.mode()).theme.dark();
            let old = w.frame.screen.borrow().switch(cmd);
            w.preferences(self.prefs, dark)?;
            if let Some(old) = old {
                w.frame.animate_switch(cmd, old);
            }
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
        let down = |key: u16| unsafe { GetKeyState(key as i32) < 0 };
        let (ctrl, alt, shift) = (down(VK_CONTROL), down(VK_MENU), down(VK_SHIFT));
        let Some(i) = self.index(hwnd) else {
            return ctrl
                && !shift
                && msg.message != WM_MOUSEWHEEL
                && self.stickies.accelerator(hwnd, msg.wParam as u16, alt);
        };
        let w = &self.windows[i];
        let f = &w.frame;
        let pro = w.mode() == Mode::Pro;
        let send = |cmd: Cmd| {
            // Consume blocked chords too. Rich Edit has built-in formatting
            // shortcuts that should never run in the Light editor.
            if cmd.allowed(w.mode()) {
                event::invoke(hwnd, cmd);
            }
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
        if ctrl && alt && !shift && key == VK_N {
            return send(Cmd::NewSticky);
        }
        if pro && msg.hwnd == w.source().0 && f.columns.borrow().count() > 0 {
            match key {
                VK_ESCAPE => {
                    if f.columns.borrow().preediting() {
                        w.source().finish_column_ime(false);
                        return true;
                    }
                    f.columns.borrow_mut().escape(w.source());
                    event::queue(hwnd, Event::Cursor);
                    return true;
                }
                VK_C | VK_INSERT if ctrl && !alt && !shift => return send(Cmd::Copy),
                VK_X if ctrl && !alt && !shift => return send(Cmd::Cut),
                VK_DELETE if shift && !ctrl && !alt => return send(Cmd::Cut),
                _ => (),
            }
        }
        if key == VK_ESCAPE && (f.cancel_image_drag() || f.cancel_drag()) {
            return true;
        }
        let field = f.is_field(msg.hwnd);
        let panel = w.panel();
        if let Some(s) = f.sidebar.as_ref().filter(|s| msg.hwnd == s.book_name) {
            match key {
                VK_ESCAPE => s.cancel_rename(),
                VK_RETURN | VK_TAB => event::queue(hwnd, Event::CommitBookName),
                VK_A if ctrl && !alt => unsafe {
                    SendMessageW(
                        s.book_name,
                        windows_sys::Win32::UI::Controls::EM_SETSEL,
                        0,
                        -1,
                    );
                },
                _ => return false,
            }
            return true;
        }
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
                VK_Q if !shift => return send(Cmd::CloseWindow),
                VK_T => return send(Cmd::New),
                VK_N if pro && shift => return send(Cmd::Library(Lib::NewBook)),
                VK_N if pro => return send(Cmd::Library(Lib::NewNote)),
                VK_N => return send(Cmd::NewWindow),
                VK_M if pro && shift && !panel => return send(Cmd::Show(Menu::Move)),
                VK_M if shift && !panel && w.count() > 1 => return send(Cmd::Detach),
                VK_O if shift => return send(if pro { Cmd::NewWindow } else { Cmd::OpenPro }),
                VK_F if pro && shift => return send(Cmd::Library(Lib::Filter)),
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
        if let Some(s) = &f.sidebar {
            if !ctrl && !alt {
                match key {
                    VK_ESCAPE if msg.hwnd == s.title => {
                        w.reset_title();
                        f.focus_body();
                        return true;
                    }
                    VK_RETURN | VK_TAB if msg.hwnd == s.title => {
                        f.focus_body();
                        return true;
                    }
                    VK_UP | VK_DOWN if shift && msg.hwnd == s.books => {
                        return send(Cmd::Library(Lib::MoveBook {
                            down: key == VK_DOWN,
                        }));
                    }
                    VK_F2 if msg.hwnd == s.books => return send(Cmd::Library(Lib::RenameBook)),
                    VK_F2 => return send(Cmd::Library(Lib::RenameNote)),
                    VK_ESCAPE if s.contains(msg.hwnd) => {
                        return send(Cmd::Library(Lib::ClearFilter))
                    }
                    VK_RETURN | VK_DOWN if msg.hwnd == s.filter => {
                        if f.screen
                            .borrow()
                            .pro
                            .as_ref()
                            .is_some_and(|p| !p.notes.is_empty())
                        {
                            return send(Cmd::Library(Lib::Note(0)));
                        }
                        return true;
                    }
                    VK_RETURN if s.is_list(msg.hwnd) => {
                        f.focus_body();
                        return true;
                    }
                    VK_TAB if s.contains(msg.hwnd) => {
                        let target = match (msg.hwnd, shift) {
                            (h, false) if h == s.books => s.filter,
                            (h, true) if h == s.filter => s.books,
                            (h, false) if h == s.filter => s.notes,
                            (h, true) if h == s.notes => s.filter,
                            _ => std::ptr::null_mut(),
                        };
                        if !target.is_null() && unsafe { IsWindowVisible(target) != 0 } {
                            unsafe {
                                SetFocus(target);
                            }
                        } else {
                            f.focus_body();
                        }
                        return true;
                    }
                    _ => (),
                }
            }
        }
        if ctrl && !alt {
            let cmd = match key {
                VK_R if pro && !shift => Cmd::Library(Lib::Refresh),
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
                VK_U => return true,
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
            VK_F5 if !ctrl && !alt && !shift && msg.hwnd == w.source().0 => {
                send(Cmd::InsertDateTime)
            }
            VK_TAB if field => {
                w.field_tab();
                true
            }
            VK_RETURN
                if pro
                    && !ctrl
                    && !alt
                    && !shift
                    && msg.hwnd == w.source().0
                    && w.has_document()
                    && w.view() != View::Preview
                    && f.columns.borrow().count() == 0 =>
            {
                w.source().list_enter()
            }
            VK_TAB
                if !ctrl
                    && !alt
                    && msg.hwnd == w.source().0
                    && w.has_document()
                    && w.view() != View::Preview
                    && f.columns.borrow().count() == 0 =>
            {
                w.source()
                    .indent_selection(w.mode(), shift)
                    .unwrap_or_else(|error| {
                        f.notice(error.to_string());
                        true
                    })
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{notebook::tests::Scratch, window::tests::init_ui};

    #[test]
    fn enter_and_tab_follow_editor_mode() {
        let _guard = edit::test_ui();
        let (data, pro) = crate::window::tests::test_pro();
        let resident = Resident::acquire(&Launch::default()).unwrap().unwrap();
        let mut app = App::new(resident, Settings::default(), data.0.join("session.dat"));
        let light = app.new_window().unwrap();
        let pro = app.push(pro);
        for i in [light, pro] {
            let ed = app.windows[i].source();
            let press = |key: u16, shift: bool| unsafe {
                let mut saved = [0u8; 256];
                assert_ne!(GetKeyboardState(saved.as_mut_ptr()), 0);
                let mut keys = [0u8; 256];
                keys[VK_SHIFT as usize] = if shift { 0x80 } else { 0 };
                assert_ne!(SetKeyboardState(keys.as_ptr()), 0);
                let handled = app.accelerator(&MSG {
                    hwnd: ed.0,
                    message: WM_KEYDOWN,
                    wParam: key as usize,
                    ..Default::default()
                });
                assert_ne!(SetKeyboardState(saved.as_ptr()), 0);
                handled
            };
            ed.set_source("- [x] 한글💡").unwrap();
            ed.select(ed.len(), ed.len());
            assert!(!press(VK_RETURN, true));
            assert_eq!(press(VK_RETURN, false), i == pro);
            if i == pro {
                assert_eq!(ed.text().unwrap(), "- [x] 한글💡\r- [ ] ");
                assert!(press(VK_RETURN, false));
                assert_eq!(ed.text().unwrap(), "- [x] 한글💡\r");
                ed.command(windows_sys::Win32::UI::Controls::EM_UNDO);
                assert_eq!(ed.text().unwrap(), "- [x] 한글💡\r- [ ] ");
                ed.set_source("8. 앞뒤").unwrap();
                ed.select(4, 4);
                assert!(press(VK_RETURN, false));
                assert_eq!(ed.text().unwrap(), "8. 앞\r9. 뒤");
                ed.select(0, 2);
                assert!(!press(VK_RETURN, false));
                ed.set_source("~~~\r- 예시").unwrap();
                ed.select(ed.len(), ed.len());
                assert!(!press(VK_RETURN, false));
            }
            let tab = |shift| press(VK_TAB, shift);
            let source = "가💡\r\r  나";
            let indented = if i == pro {
                "    가💡\r    \r      나"
            } else {
                "\t가💡\r\t\r\t  나"
            };
            ed.set_source(source).unwrap();
            if i == pro {
                assert!(tab(false));
                assert_eq!(ed.text().unwrap(), "    가💡\r\r  나");
                assert!(tab(true));
                assert_eq!(ed.text().unwrap(), source);
            } else {
                assert!(!tab(false));
            }
            ed.select(0, 3);
            assert_eq!(tab(false), i == pro);
            if i == pro {
                assert_eq!(ed.text().unwrap(), "    \r\r  나");
                ed.set_source(source).unwrap();
            }
            ed.select(0, -1);
            assert!(tab(false));
            assert_eq!(ed.text().unwrap(), indented);
            assert_eq!(ed.selected().unwrap(), indented);
            assert!(tab(true));
            assert_eq!(ed.selected().unwrap(), source);
            app.windows[i].edit_command(Cmd::Undo).unwrap();
            assert_eq!(ed.text().unwrap(), indented);
            app.windows[i].edit_command(Cmd::Undo).unwrap();
            assert_eq!(ed.text().unwrap(), source);
            app.windows[i].edit_command(Cmd::Redo).unwrap();
            assert_eq!(ed.text().unwrap(), indented);
        }
    }

    #[test]
    fn read_only_commands_do_not_invalidate_recovery() {
        let _guard = edit::test_ui();
        init_ui();
        let data = Scratch::new();
        let path = data.0.join("session.dat");
        let resident = Resident::acquire(&Launch::default()).unwrap().unwrap();
        let mut app = App::new(resident, Settings::default(), path.clone());
        let i = app.new_window().unwrap();
        let hwnd = app.windows[i].hwnd();
        let ed = app.windows[i].source();
        ed.replace("복원할 글");
        app.process(hwnd, Event::Content(ed.0)).unwrap();
        app.process(app.resident.hwnd, Event::SaveSession).unwrap();
        let snapshot = std::fs::read(&path).unwrap();
        app.process(hwnd, Event::Command(Cmd::SelectAll)).unwrap();
        assert!(app.light_checkpointed);
        assert!(!UNSAVED.get());
        app.process(app.resident.hwnd, Event::SaveSession).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), snapshot);
        ed.replace("변경");
        app.process(hwnd, Event::Content(ed.0)).unwrap();
        assert!(!app.light_checkpointed);
        assert!(UNSAVED.get());
    }

    #[test]
    fn reordered_drafts_restore_in_drop_order_and_stale_drags_are_ignored() {
        let _guard = edit::test_ui();
        init_ui();
        let data = Scratch::new();
        let path = data.0.join("session.dat");
        let resident = Resident::acquire(&Launch::default()).unwrap().unwrap();
        let mut app = App::new(resident, Settings::default(), path.clone());
        let i = app.new_window().unwrap();
        let w = &mut app.windows[i];
        let owner = w.hwnd();
        let first = w.source();
        first.replace("첫 번째");
        first.select(2, 4);
        w.blank().unwrap();
        w.source().replace("둘째");
        w.blank().unwrap();
        let stale = w.source().0;
        w.close_tab(2).unwrap();
        app.checkpoint(i).unwrap();
        let drop = |editor| Event::DropTab {
            editor,
            window: owner,
            target: TabTarget::Insert(2),
        };
        app.process(owner, drop(stale)).unwrap();
        assert!(app.light_checkpointed);
        app.process(owner, drop(first.0)).unwrap();
        assert!(!app.light_checkpointed);
        assert!(UNSAVED.get());
        app.checkpoint(i).unwrap();
        let mut restored = session::load(&path, Settings::default())
            .unwrap()
            .0
            .unwrap();
        assert_eq!(restored.current(), 1);
        assert_eq!(restored.source().selected().unwrap(), "번째");
        restored.select(0).unwrap();
        assert_eq!(restored.source().text().unwrap(), "둘째");
    }

    #[test]
    #[ignore = "Uses three visible test windows on an interactive Windows desktop"]
    fn captured_tab_drops_reach_other_frames_and_native_sidebar_lists() {
        use windows_sys::Win32::{
            Foundation::POINT, Graphics::Gdi::MapWindowPoints, System::SystemServices::MK_LBUTTON,
        };
        let _guard = edit::test_ui();
        init_ui();
        let data = Scratch::new();
        let child = data.0.join(r"Notebooks\업무\세부");
        std::fs::create_dir_all(&child).unwrap();
        let resident = Resident::acquire(&Launch::default()).unwrap().unwrap();
        let mut app = App::new(resident, Settings::default(), data.0.join("session.dat"));
        let other = app.new_window().unwrap();
        let light = app.new_window().unwrap();
        let pro = app.pro_window().unwrap();
        for (i, x) in [(light, 445), (other, 0), (pro, 0)] {
            let frame = &app.windows[i].frame;
            let scale = frame.scale.get();
            unsafe {
                SetWindowPos(
                    frame.hwnd,
                    null_mut(),
                    scale.px(x + 32),
                    scale.px(48),
                    scale.px(940),
                    scale.px(500),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
        let moving = app.windows[light].source();
        moving.replace("첫 초안");
        app.windows[light].blank().unwrap();
        app.windows[light].source().replace("두 번째");
        app.windows[other].source().replace("다른 창");

        // Deliver client-coordinate mouse messages only to our source HWND.
        // The normal window procedure must resolve the window at the screen
        // point, including the child list box, and defer the move to App.
        let gesture = |app: &mut App, dest: usize, x: i32, y: i32, cancel: bool| {
            // Only two frames participate in a gesture. Keep their target
            // areas separate even if the OS declines to raise either one.
            unsafe {
                ShowWindow(
                    app.windows[if dest == pro { other } else { pro }].hwnd(),
                    SW_HIDE,
                );
            }
            app.show(dest);
            app.show(light);
            let source = app.windows[light].hwnd();
            let tab = app.windows[light]
                .frame
                .layout
                .borrow()
                .button(Cmd::Tab(0))
                .unwrap();
            let mut pt = POINT { x, y };
            let xy = |x: i32, y: i32| x as u16 as isize | ((y as u16 as isize) << 16);
            unsafe {
                MapWindowPoints(app.windows[dest].hwnd(), null_mut(), &mut pt, 1);
                let covered = app
                    .index(GetAncestor(WindowFromPoint(pt), GA_ROOT))
                    .is_none();
                MapWindowPoints(null_mut(), source, &mut pt, 1);
                SendMessageW(
                    source,
                    WM_LBUTTONDOWN,
                    MK_LBUTTON as usize,
                    xy(tab.mid_x(), tab.mid_y()),
                );
                assert_eq!(GetCapture(), source);
                SendMessageW(source, WM_MOUSEMOVE, MK_LBUTTON as usize, xy(pt.x, pt.y));
                if covered {
                    app.windows[light].frame.drag_over_covered_window(
                        pt,
                        app.windows[dest].hwnd(),
                        !cancel,
                    );
                }
                if cancel {
                    assert!(app.accelerator(&MSG {
                        hwnd: app.windows[light].source().0,
                        message: WM_KEYDOWN,
                        wParam: VK_ESCAPE as usize,
                        ..Default::default()
                    }));
                }
                SendMessageW(source, WM_LBUTTONUP, 0, xy(pt.x, pt.y));
                assert!(GetCapture().is_null());
            }
            while let Some((hwnd, event)) = event::pop() {
                app.process(hwnd, event).unwrap();
            }
        };
        let tab = app.windows[other]
            .frame
            .layout
            .borrow()
            .button(Cmd::Tab(0))
            .unwrap();
        gesture(&mut app, other, tab.x + 4, tab.mid_y(), true);
        assert_eq!(app.windows[light].count(), 2);
        gesture(&mut app, other, tab.x + 4, tab.mid_y(), false);
        assert_eq!(app.windows[light].count(), 1);
        assert_eq!(app.windows[other].source().0, moving.0);
        assert_eq!(app.windows[other].current(), 0);
        assert_eq!(app.windows[other].count(), 2);
        assert_eq!(app.recent_light(), Some(other));
        let frame = &app.windows[pro].frame;
        let books = frame.layout.borrow().panes.book_list;
        let notes = frame.layout.borrow().panes.note_list;
        let row = frame.scale.get().px(38);
        gesture(&mut app, pro, books.mid_x(), books.y + 3 * row, false);
        assert!(!app.windows[pro].has_document());
        assert!(app.windows[light].dirty());
        gesture(&mut app, pro, books.mid_x(), books.y + row + row / 2, false);
        assert!(app.windows[light].empty_session());
        assert_eq!(
            std::fs::read_to_string(child.join("두 번째.md")).unwrap(),
            "두 번째"
        );
        app.windows[light].source().replace("목록에 추가");
        gesture(&mut app, pro, notes.mid_x(), notes.y + row, false);
        assert!(app.windows[light].empty_session());
        assert_eq!(app.windows[pro].source().text().unwrap(), "목록에 추가");
        assert!(child.join("목록에 추가.md").exists());
        assert_eq!(
            app.windows[pro]
                .frame
                .screen
                .borrow()
                .pro
                .as_ref()
                .unwrap()
                .notes
                .len(),
            2
        );

        // The editor is a child HWND. Dropping there appends the active,
        // last tab, and later edits must be routed to its new owner.
        let last = app.windows[light].source();
        last.replace("마지막 초안");
        last.select(4, 6);
        let area = app.windows[other].frame.layout.borrow().editor;
        gesture(&mut app, other, area.x + 30, area.mid_y(), false);
        assert!(app.windows[light].empty_session());
        assert_eq!(app.windows[other].current(), 2);
        assert_eq!(app.windows[other].source().0, last.0);
        assert_eq!(last.selected().unwrap(), "초안");
        last.replace("수정");
        assert_eq!(last.text().unwrap(), "마지막 수정");
        while let Some((hwnd, event)) = event::pop() {
            if let Event::Content(child) = event {
                assert_eq!(child, last.0);
                assert_eq!(hwnd, app.windows[other].hwnd(), "change notification owner");
            }
            app.process(hwnd, event).unwrap();
        }
        let display = app.windows[other].frame.screen.borrow();
        assert_eq!(display.tabs[2].name, "마지막 수정");
        assert!(display.tabs[2].dirty);
    }

    #[test]
    fn zoom_changes_only_windows_in_the_requesting_mode() {
        let _guard = edit::test_ui();
        init_ui();
        let data = Scratch::new();
        let resident = Resident::acquire(&Launch::default()).unwrap().unwrap();
        let mut app = App::new(resident, Settings::default(), data.0.join("session.dat"));
        let first = app.new_window().unwrap();
        let other = app.new_window().unwrap();
        let pro = app.pro_window().unwrap();
        let light_hwnd = app.windows[first].hwnd();
        let pro_hwnd = app.windows[pro].hwnd();
        app.process(light_hwnd, Event::Command(Cmd::Zoom(20)))
            .unwrap();
        app.process(pro_hwnd, Event::Command(Cmd::Zoom(-10)))
            .unwrap();
        let current = |w: &Window| w.frame.screen.borrow().current_view().zoom;
        assert_eq!(current(&app.windows[first]), 120);
        assert_eq!(current(&app.windows[other]), 120);
        assert_eq!(current(&app.windows[pro]), 90);
        app.process(light_hwnd, Event::Command(Cmd::ZoomTo(100)))
            .unwrap();
        assert_eq!(current(&app.windows[other]), 100);
        assert_eq!(current(&app.windows[pro]), 90);
        assert_eq!((app.prefs.light.zoom, app.prefs.pro.zoom), (100, 90));
    }

    #[test]
    fn opening_pro_closes_only_the_empty_light_window_that_requested_it() {
        let _guard = edit::test_ui();
        init_ui();
        let data = Scratch::new();
        let resident = Resident::acquire(&Launch::default()).unwrap().unwrap();
        let mut app = App::new(resident, Settings::default(), data.0.join("session.dat"));
        let light = app.new_window().unwrap();
        app.command(light, Cmd::OpenPro).unwrap();
        assert_eq!(app.windows.len(), 1);
        assert_eq!(app.windows[0].mode(), Mode::Pro);
        let pro = app.windows[0].hwnd();

        let empty = app.new_window().unwrap();
        let work = app.new_window().unwrap();
        app.windows[work].source().replace("작업 중");
        app.command(work, Cmd::OpenPro).unwrap();
        assert_eq!(app.windows.len(), 3);
        app.show(work);
        app.command(empty, Cmd::OpenPro).unwrap();
        assert_eq!(app.windows.len(), 2);
        assert_eq!(app.last, pro);
        let work = app.sole_light().unwrap();
        assert_eq!(app.windows[work].source().text().unwrap(), "작업 중");
    }

    #[test]
    fn pro_is_unique_and_does_not_steal_the_most_recent_light_target_or_snapshot() {
        let _guard = edit::test_ui();
        init_ui();
        let data = Scratch::new();
        let path = data.0.join("session.dat");
        let resident = Resident::acquire(&Launch::default()).unwrap().unwrap();
        let mut app = App::new(resident, Settings::default(), path.clone());
        let pro = app.pro_window().unwrap();
        let pro_hwnd = app.windows[pro].hwnd();
        assert!(!path.exists());
        assert!(app.restore_light().unwrap().is_none());
        let first = app.new_window().unwrap();
        let other = app.new_window().unwrap();
        app.activated(first);
        app.activated(pro);
        assert_eq!(app.recent(), pro);
        assert_eq!(app.recent_light(), Some(first));
        assert_eq!(app.restore_light().unwrap(), Some(first));
        assert_eq!(app.sole_light(), None);
        assert_eq!(app.pro_window().unwrap(), pro);
        assert_eq!(app.windows.len(), 3);

        app.windows.remove(other);
        assert_eq!(app.sole_light(), Some(first));
        app.windows[first].source().replace("작업 중");
        app.update_dirty(Mode::Light);
        assert_eq!(app.unprotected_window(), Some(first));
        app.checkpoint(first).unwrap();
        let snapshot = std::fs::read(&path).unwrap();
        assert!(!UNSAVED.get());
        app.windows[pro].copy_into_book("기록", "").unwrap();
        app.windows[pro].source().replace("작성 중");
        app.update_dirty(Mode::Pro);
        assert_eq!(app.unprotected_window(), Some(pro));
        assert!(UNSAVED.get());
        app.process(pro_hwnd, Event::SaveNote).unwrap();
        assert!(!UNSAVED.get());
        assert!(app.light_checkpointed);
        assert_eq!(std::fs::read(&path).unwrap(), snapshot);

        app.windows.remove(first);
        assert_eq!(app.sole_light(), None);
        assert_eq!(app.recent_light(), None);
        let restored = app.restore_light().unwrap().unwrap();
        assert_eq!(app.windows[restored].source().text().unwrap(), "작업 중");
        let pro = app.pro_window().unwrap();
        assert_eq!(app.windows[pro].hwnd(), pro_hwnd);
    }
}
