pub mod jump_list;
pub mod taskbar;

use crate::{
    command::{Cmd, Mode},
    document::wide,
    event::{invoke, queue, Event},
};
use std::{
    cell::Cell,
    ffi::OsString,
    io,
    mem::size_of,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
    ptr::{null, null_mut},
    time::Duration,
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND},
        System::{
            DataExchange::COPYDATASTRUCT, LibraryLoader::GetModuleHandleW, Threading::CreateMutexW,
        },
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT},
            Shell::*,
            WindowsAndMessaging::*,
        },
    },
};

#[cfg(not(test))]
const CLASS: *const u16 = w!("NoteXX.Resident.1.B564B6DF");
#[cfg(not(test))]
const MUTEX: *const u16 = w!("Local\\NoteXX.Resident.1.B564B6DF");
#[cfg(test)]
const CLASS: *const u16 = w!("NoteXX.TestResident.1.B564B6DF");
#[cfg(test)]
const MUTEX: *const u16 = w!("Local\\NoteXX.TestResident.1.B564B6DF");
pub const SESSION_TIMER: usize = 902;
const TRAY: u32 = WM_APP + 11;
const REQUEST: usize = 0x59424531;
const MAX_IPC_WORDS: usize = 512 * 1024;
thread_local! {
    static TASKBAR_CREATED:Cell<u32>=const {Cell::new(0)};
    pub static UNSAVED:Cell<bool>=const {Cell::new(false)};
}

#[derive(Default, PartialEq, Debug)]
pub struct Launch {
    pub mode: Mode,
    pub window: bool,
    pub tab: bool,
    pub files: Vec<PathBuf>,
}

impl Launch {
    pub fn arguments(args: impl IntoIterator<Item = OsString>) -> Self {
        let mut result = Self::default();
        let mut options = true;
        for arg in args {
            if options && arg == "--" {
                options = false;
            } else if options && arg == "--pro" {
                result.mode = Mode::Pro;
            } else if options && arg == "--light" {
                result.mode = Mode::Light;
            } else if options && arg == "--new-window" {
                result.window = true;
            } else if options && arg == "--new-tab" {
                result.tab = true;
            } else if !arg.is_empty() {
                let path = PathBuf::from(arg);
                result
                    .files
                    .push(std::path::absolute(&path).unwrap_or(path));
            }
        }
        // A notebook workspace never creates a second window or a tab.
        if result.mode == Mode::Pro {
            result.window = false;
            result.tab = false;
        }
        result
    }
    /// A taskbar middle-click starts a second copy with no file arguments.
    /// The broker forwards that request to the existing UI thread.
    pub fn wants_new_window(&self, visible: bool) -> bool {
        self.mode == Mode::Light && (self.window || (visible && !self.tab && self.files.is_empty()))
    }
    fn encode(&self) -> Vec<u16> {
        // Keep the original two-word header for existing Light launchers.
        let target = if self.mode == Mode::Pro {
            2
        } else {
            self.window as u16
        };
        let mut words = vec![target, self.tab as u16];
        for path in &self.files {
            words.extend(path.as_os_str().encode_wide());
            words.push(0);
        }
        words
    }
    fn decode(words: &[u16]) -> Option<Self> {
        if words.len() < 2
            || words[0] > 2
            || words[1] > 1
            || (words[0] == 2 && words[1] != 0)
            || words.len() > MAX_IPC_WORDS
        {
            return None;
        }
        let mut request = Self {
            mode: if words[0] == 2 {
                Mode::Pro
            } else {
                Mode::Light
            },
            window: words[0] == 1,
            tab: words[1] == 1,
            files: Vec::new(),
        };
        if words.len() > 2 {
            if words.last() != Some(&0) {
                return None;
            }
            for part in words[2..words.len() - 1].split(|w| *w == 0) {
                if part.is_empty() || request.files.len() >= 256 || part.len() > 32767 {
                    return None;
                }
                let path = PathBuf::from(OsString::from_wide(part));
                if !path.is_absolute() {
                    return None;
                }
                request.files.push(path);
            }
        }
        Some(request)
    }
}

pub fn app_icon(mode: Mode, size: i32) -> HICON {
    unsafe {
        LoadImageW(
            GetModuleHandleW(null()),
            std::ptr::without_provenance(taskbar::icon_resource(mode)),
            IMAGE_ICON,
            size,
            size,
            LR_SHARED,
        )
    }
}

struct Lock(HANDLE);
impl Drop for Lock {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

pub struct Resident {
    _lock: Lock,
    pub hwnd: HWND,
    pub tray: bool,
}

impl Resident {
    pub fn acquire(launch: &Launch) -> io::Result<Option<Self>> {
        unsafe {
            let mutex = CreateMutexW(null(), 0, MUTEX);
            if mutex.is_null() {
                return Err(io::Error::last_os_error());
            }
            let existing = GetLastError() == ERROR_ALREADY_EXISTS;
            let lock = Lock(mutex);
            if existing {
                let words = launch.encode();
                let data = COPYDATASTRUCT {
                    dwData: REQUEST,
                    cbData: (words.len() * 2) as u32,
                    lpData: words.as_ptr().cast_mut().cast(),
                };
                for _ in 0..100 {
                    let target = FindWindowW(CLASS, null());
                    if !target.is_null() {
                        let mut pid = 0;
                        GetWindowThreadProcessId(target, &mut pid);
                        if pid != 0 {
                            AllowSetForegroundWindow(pid);
                        }
                        let mut response = 0;
                        let ok = SendMessageTimeoutW(
                            target,
                            WM_COPYDATA,
                            0,
                            (&data as *const COPYDATASTRUCT) as isize,
                            SMTO_ABORTIFHUNG | SMTO_BLOCK,
                            3500,
                            &mut response,
                        );
                        if ok != 0 && response == 1 {
                            return Ok(None);
                        }
                        return Err(io::Error::other(
                            "실행 중인 NoteXX가 응답하지 않습니다. 잠시 후 다시 시도해 주세요.",
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
                return Err(io::Error::other(
                    "이전 창을 찾지 못했습니다. NoteXX를 다시 실행해 주세요.",
                ));
            }
            let instance = GetModuleHandleW(null());
            let class = WNDCLASSW {
                hInstance: instance,
                lpfnWndProc: Some(procedure),
                lpszClassName: CLASS,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(io::Error::last_os_error());
            }
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                CLASS,
                w!("NoteXX"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            if hwnd.is_null() {
                return Err(io::Error::last_os_error());
            }
            TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
            Ok(Some(Self {
                _lock: lock,
                hwnd,
                tray: false,
            }))
        }
    }
    fn icon_data(&self) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: TRAY,
            hIcon: app_icon(Mode::Light, 32),
            ..Default::default()
        };
        for (unit, c) in data.szTip.iter_mut().zip(wide("NoteXX · 클릭하여 열기")) {
            *unit = c;
        }
        data
    }
    pub fn set_tray(&mut self, on: bool) {
        if on == self.tray {
            return;
        }
        let data = self.icon_data();
        let ok = unsafe { Shell_NotifyIconW(if on { NIM_ADD } else { NIM_DELETE }, &data) != 0 };
        self.tray = on && ok;
    }
}
impl Drop for Resident {
    fn drop(&mut self) {
        self.set_tray(false);
        unsafe {
            DestroyWindow(self.hwnd);
            UnregisterClassW(CLASS, GetModuleHandleW(null()));
        }
    }
}

fn tray_left_click(shift: bool) -> Cmd {
    if shift {
        Cmd::OpenPro
    } else {
        Cmd::Reopen
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        WM_COPYDATA if lp != 0 => {
            let packet = &*(lp as *const COPYDATASTRUCT);
            let size = packet.cbData as usize;
            if packet.dwData != REQUEST
                || !(4..=MAX_IPC_WORDS * 2).contains(&size)
                || size % 2 != 0
                || packet.lpData.is_null()
                || !(packet.lpData as *const u16).is_aligned()
            {
                return 0;
            }
            let words = std::slice::from_raw_parts(packet.lpData.cast::<u16>(), size / 2);
            if let Some(request) = Launch::decode(words) {
                queue(hwnd, Event::Launch(request));
                return 1;
            }
            0
        }
        TRAY => {
            match lp as u32 {
                WM_LBUTTONUP => {
                    invoke(hwnd, tray_left_click(GetAsyncKeyState(VK_SHIFT as i32) < 0))
                }
                WM_MBUTTONUP => invoke(hwnd, Cmd::NewWindow),
                WM_RBUTTONUP | WM_CONTEXTMENU => queue(hwnd, Event::TrayMenu),
                _ => (),
            }
            0
        }
        WM_CLOSE => {
            invoke(hwnd, Cmd::Quit);
            0
        }
        WM_QUERYENDSESSION if UNSAVED.get() => {
            queue(hwnd, Event::SessionBlocked);
            0
        }
        WM_ENDSESSION if wp != 0 => {
            PostQuitMessage(0);
            0
        }
        WM_TIMER if wp == crate::sticky::SAVE_TIMER => {
            KillTimer(hwnd, wp);
            queue(hwnd, Event::Sticky(crate::sticky::Action::Save));
            0
        }
        WM_TIMER if wp == SESSION_TIMER => {
            KillTimer(hwnd, SESSION_TIMER);
            queue(hwnd, Event::SaveSession);
            0
        }
        WM_TIMER if wp == 901 => {
            queue(hwnd, Event::UpdateTick);
            0
        }
        n if n == WM_APP + 33 => {
            queue(hwnd, Event::UpdateReady);
            0
        }
        WM_DWMCOLORIZATIONCOLORCHANGED | WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
            queue(hwnd, Event::SystemTheme);
            0
        }
        n if n != 0 && n == TASKBAR_CREATED.get() => {
            queue(hwnd, Event::TaskbarCreated);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub unsafe fn dropped_files(drop: HDROP) -> Vec<PathBuf> {
    let count = DragQueryFileW(drop, u32::MAX, null_mut(), 0);
    let mut files = Vec::new();
    for i in 0..count {
        let len = DragQueryFileW(drop, i, null_mut(), 0);
        let mut buf = vec![0; len as usize + 1];
        let got = DragQueryFileW(drop, i, buf.as_mut_ptr(), len + 1);
        if got > 0 {
            files.push(PathBuf::from(OsString::from_wide(&buf[..got as usize])));
        }
    }
    DragFinish(drop);
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_left_click_opens_pro_only_with_shift() {
        assert_eq!(tray_left_click(false), Cmd::Reopen);
        assert_eq!(tray_left_click(true), Cmd::OpenPro);
    }

    #[test]
    fn relaunch_opens_window_except_for_tray_files_and_explicit_tab() {
        for (args, visible, expected) in [
            (vec![], true, true),
            (vec![], false, false),
            (vec!["--new-window"], false, true),
            (vec!["--new-tab"], true, false),
            (vec!["file.md"], true, false),
        ] {
            let request = Launch::arguments(args.into_iter().map(OsString::from));
            let forwarded = Launch::decode(&request.encode()).unwrap();
            assert_eq!(forwarded.wants_new_window(visible), expected);
        }
    }
    #[test]
    fn second_launch_wakes_the_existing_message_loop() {
        let _guard = crate::edit::test_ui();
        let host = Resident::acquire(&Launch::default()).unwrap().unwrap();
        let request =
            || Launch::arguments(["--new-window", "메모 📖 1.md", "둘.txt"].map(OsString::from));
        let sender = std::thread::spawn(move || Resident::acquire(&request()).unwrap().is_none());
        let mut msg = MSG::default();
        let start = std::time::Instant::now();
        while !sender.is_finished() && start.elapsed() < Duration::from_secs(6) {
            // PeekMessage also dispatches synchronous inter-thread messages.
            unsafe {
                PeekMessageW(&mut msg, host.hwnd, 0, 0, PM_REMOVE);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(sender.join().unwrap());
        let mut launches = vec![];
        while let Some((to, event)) = crate::event::pop() {
            if let Event::Launch(args) = event {
                assert_eq!(to, host.hwnd);
                launches.push(args);
            }
        }
        assert_eq!(launches, [request()]);
    }

    #[test]
    fn ipc_filenames_keep_unicode_spaces_and_arguments() {
        let start = Launch::arguments(
            [
                "--new-window",
                "문서 1.md",
                "C:\\emoji💡.txt",
                "--",
                "--new-tab",
            ]
            .map(OsString::from),
        );
        assert_eq!(start.files.len(), 3);
        assert!(start.window && !start.tab);
        assert!(start.files.iter().all(|p| p.is_absolute()));
        assert_eq!(Launch::decode(&start.encode()).unwrap(), start);
        assert!(Launch::decode(&[0, 0, 97, 0]).is_none());
        assert!(Launch::decode(&[0, 2]).is_none());
        assert!(Launch::decode(&[1, 0, 65]).is_none());
    }

    #[test]
    fn pro_requests_survive_ipc_and_cannot_request_tabs_or_another_pro_window() {
        let pro = Launch::arguments(
            [
                "--new-window",
                "--pro",
                "--new-tab",
                "읽기.md",
                "--",
                "--light",
            ]
            .map(OsString::from),
        );
        assert_eq!(pro.mode, Mode::Pro);
        assert!(!pro.tab && !pro.window && !pro.wants_new_window(true));
        assert_eq!(pro.files.len(), 2);
        assert_eq!(Launch::decode(&pro.encode()).unwrap(), pro);
        assert!(!Launch::arguments(["--pro"].map(OsString::from)).wants_new_window(true));
        assert_eq!(
            Launch::arguments(["--pro", "--light"].map(OsString::from)),
            Launch::default()
        );
        assert_eq!(Launch::decode(&[0, 0]).unwrap(), Launch::default());
        assert!(Launch::decode(&[2, 1]).is_none());
        assert!(Launch::decode(&[3, 0]).is_none());
    }
}
