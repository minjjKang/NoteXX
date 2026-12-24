//! Native window procedures are reentrant (notably during modal dialogs).
//! They only enqueue document changes. The owning message loop handles one at
//! a time, with no borrowed application state inside a callback.
use crate::{
    command::{Cmd, LibraryCmd},
    layout::TabTarget,
    shell::Launch,
};
use std::{cell::RefCell, collections::VecDeque, path::PathBuf};
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    UI::WindowsAndMessaging::{PostMessageW, WM_APP},
};

pub enum Event {
    Command(Cmd),
    Launch(Launch),
    Files(Vec<PathBuf>),
    Activated,
    Content(HWND),
    Cursor,
    Scroll,
    RefreshPreview,
    Resized,
    SaveZoom,
    SaveSession,
    SaveNote,
    FilterChanged,
    CommitTitle,
    CommitBookName,
    LibraryMenu(LibraryCmd, POINT),
    DropNote {
        row: usize,
        book: usize,
        revision: u64,
    },
    SystemTheme,
    TaskbarCreated,
    UpdateTick,
    UpdateReady,
    TrayMenu,
    SessionBlocked,
    PreviewClick(POINT),
    DropTab {
        editor: HWND,
        window: HWND,
        target: TabTarget,
    },
    TabMenu(usize, POINT),
    Context(POINT),
    FieldMenu(HWND, POINT),
    FieldChanged,
}

thread_local! {
    static PENDING: RefCell<VecDeque<(HWND,Event)>> = const { RefCell::new(VecDeque::new()) };
}
pub fn queue(owner: HWND, event: Event) {
    let wake = PENDING.with(|q| {
        let mut q = q.borrow_mut();
        let wake = q.is_empty();
        q.push_back((owner, event));
        wake
    });
    // A sent message (e.g. WM_COPYDATA) may arrive inside GetMessageW.
    if wake {
        unsafe {
            PostMessageW(owner, WM_APP + 20, 0, 0);
        }
    }
}
pub fn pop() -> Option<(HWND, Event)> {
    PENDING.with(|q| q.borrow_mut().pop_front())
}
pub fn invoke(hwnd: HWND, cmd: Cmd) {
    queue(hwnd, Event::Command(cmd));
}
