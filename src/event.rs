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

// Keep the first idle save responsive. Repeated pauses share a cooldown,
// measured from the last attempt so a failing filesystem is throttled too.
#[derive(Default)]
pub struct SaveThrottle(std::cell::Cell<Option<std::time::Instant>>);

impl SaveThrottle {
    pub fn attempted(&self) {
        self.0.set(Some(std::time::Instant::now()));
    }

    pub fn reset(&self) {
        self.0.set(None);
    }

    pub fn delay_ms(&self, idle_ms: u32) -> u32 {
        self.delay_at(std::time::Instant::now(), idle_ms)
    }

    fn delay_at(&self, now: std::time::Instant, idle_ms: u32) -> u32 {
        let Some(last) = self.0.get() else {
            return idle_ms;
        };
        let elapsed = now.saturating_duration_since(last).as_millis();
        idle_ms.max(10_000u128.saturating_sub(elapsed) as u32)
    }
}

pub enum Event {
    Command(Cmd),
    Sticky(crate::sticky::Action),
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
    ImageMenu(crate::images::Link, POINT),
    ImageResize(crate::images::Link, i32),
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn frequent_edits_limit_automatic_writes_in_one_minute() {
        let start = Instant::now();
        for (interval, idle) in [(1000, 850), (2500, 2000)] {
            let timer = SaveThrottle::default();
            let mut writes = 0;
            for ms in (0..60_000).step_by(interval) {
                let now = start + Duration::from_millis(ms);
                let delay = timer.delay_at(now, idle);
                if delay < interval as u32 {
                    timer.0.set(Some(now + Duration::from_millis(delay.into())));
                    writes += 1;
                }
            }
            assert_eq!(writes, 6);
        }
    }

    #[test]
    fn repeated_pauses_share_a_deadline_without_shortening_idle_time() {
        let timer = SaveThrottle::default();
        let start = Instant::now();
        assert_eq!(timer.delay_at(start, 850), 850);
        timer.0.set(Some(start));
        let after = |ms| start + Duration::from_millis(ms);
        assert_eq!(timer.delay_at(after(1000), 850), 9000);
        assert_eq!(timer.delay_at(after(7000), 2000), 3000);
        assert_eq!(timer.delay_at(after(9500), 850), 850);
        assert_eq!(timer.delay_at(after(11000), 2000), 2000);
        timer.reset();
        assert_eq!(timer.delay_at(start, 850), 850);
    }
}
