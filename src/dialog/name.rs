//! A small native dialog for notebook names and note titles. The template uses
//! dialog units so keyboard navigation and scaling follow the Windows settings.
use super::*;
use windows_sys::Win32::{
    System::LibraryLoader::GetModuleHandleW,
    UI::{Controls::EM_SETLIMITTEXT, Input::KeyboardAndMouse::SetFocus},
};
const FIELD: i32 = 100;

fn template(title: &str, label: &str) -> Vec<u32> {
    let style =
        WS_POPUP | WS_CAPTION | WS_SYSMENU | (DS_MODALFRAME | DS_SETFONT | DS_CENTER) as u32;
    // DLGTEMPLATE followed by default menu/class, title and font.
    let mut words = vec![
        style as u16,
        (style >> 16) as u16,
        0,
        0,
        4,
        0,
        0,
        242,
        84,
        0,
        0,
    ];
    words.extend(wide(title));
    words.push(10);
    words.extend(wide("Segoe UI"));
    let mut item = |class: u16, id: i32, flags: u32, rect: [u16; 4], name: &str| {
        if words.len() % 2 != 0 {
            words.push(0);
        }
        let style = WS_CHILD | WS_VISIBLE | flags;
        words.extend([style as u16, (style >> 16) as u16, 0, 0]);
        words.extend(rect);
        words.extend([id as u16, 0xffff, class]);
        words.extend(wide(name));
        words.push(0);
    };
    item(0x82, -1, 0, [12, 10, 218, 12], label);
    item(
        0x81,
        FIELD,
        WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
        [12, 25, 218, 17],
        "",
    );
    item(
        0x80,
        IDOK,
        WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
        [118, 55, 53, 18],
        "확인",
    );
    item(0x80, IDCANCEL, WS_TABSTOP, [177, 55, 53, 18], "취소");
    // Both the base address and each DLGITEMTEMPLATE must be DWORD-aligned.
    words
        .chunks(2)
        .map(|w| u32::from(w[0]) | (u32::from(*w.get(1).unwrap_or(&0)) << 16))
        .collect()
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        WM_INITDIALOG => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, lp);
            let field = GetDlgItem(hwnd, FIELD);
            SendMessageW(field, EM_SETLIMITTEXT, 240, 0);
            SetWindowTextW(field, lp as *const u16);
            SetFocus(field);
            SendMessageW(field, EM_SETSEL, 0, -1);
            0
        }
        WM_COMMAND if wp as u16 as i32 == IDOK => {
            let buffer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut u16;
            if !buffer.is_null() {
                let len = GetDlgItemTextW(hwnd, FIELD, buffer, 256);
                EndDialog(hwnd, len as isize + 1);
            }
            1
        }
        WM_CLOSE | WM_COMMAND if msg == WM_CLOSE || wp as u16 as i32 == IDCANCEL => {
            EndDialog(hwnd, 0);
            1
        }
        _ => 0,
    }
}

pub fn prompt(owner: HWND, title: &str, label: &str, initial: &str) -> io::Result<Option<String>> {
    let layout = template(title, label);
    let mut buffer = wide(initial);
    buffer.resize(256, 0);
    buffer[255] = 0;
    // DialogBox runs synchronously. Both buffers outlive all dialog callbacks.
    let result = unsafe {
        DialogBoxIndirectParamW(
            GetModuleHandleW(std::ptr::null()),
            layout.as_ptr().cast(),
            owner,
            Some(procedure),
            buffer.as_mut_ptr() as isize,
        )
    };
    match result {
        -1 => Err(io::Error::last_os_error()),
        0 => Ok(None),
        n => String::from_utf16(&buffer[..n as usize - 1])
            .map(Some)
            .map_err(|_| io::Error::other("이름을 읽을 수 없습니다.")),
    }
}
