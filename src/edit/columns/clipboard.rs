//! Plain Unicode text only, just like the source editor's EM_PASTESPECIAL.
use crate::document::MAX_BYTES;
use windows_sys::Win32::{
    Foundation::{GlobalFree, HWND},
    System::{DataExchange::*, Memory::*},
};

const UNICODE: u32 = 13;

pub fn write(hwnd: HWND, text: &str) -> bool {
    let units = crate::document::wide(text);
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2);
        if mem.is_null() {
            return false;
        }
        let dst = GlobalLock(mem).cast::<u16>();
        if !dst.is_null() {
            std::ptr::copy_nonoverlapping(units.as_ptr(), dst, units.len());
            GlobalUnlock(mem);
            if OpenClipboard(hwnd) != 0 {
                let ok = EmptyClipboard() != 0 && !SetClipboardData(UNICODE, mem).is_null();
                CloseClipboard();
                if ok {
                    return true;
                } // Ownership transferred to Windows.
            }
        }
        GlobalFree(mem);
        false
    }
}

pub fn read(hwnd: HWND) -> Option<String> {
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return None;
        }
        let mem = GetClipboardData(UNICODE);
        let mut result = None;
        if !mem.is_null() {
            let len = GlobalSize(mem) / 2;
            let ptr = GlobalLock(mem).cast::<u16>();
            if !ptr.is_null() {
                let data = std::slice::from_raw_parts(ptr, len.min(MAX_BYTES + 1));
                if let Some(end) = data.iter().position(|&ch| ch == 0) {
                    result = String::from_utf16(&data[..end]).ok();
                }
                GlobalUnlock(mem);
            }
        }
        CloseClipboard();
        result
    }
}
