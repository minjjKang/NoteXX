//! A borderless owned dialog over a dimmed editor. The Windows dialog manager
//! handles modality, IME, Tab, Enter, Esc and focus restoration. The application
//! event queue is deliberately not drained from the nested message loop.
use super::*;
use crate::{
    layout::{Rect, Scale},
    paint::{Fonts, Palette},
};
use std::{
    cell::Cell,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HINSTANCE, RECT},
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    System::SystemServices::{SS_NOPREFIX, SS_OWNERDRAW},
    UI::{
        Controls::{
            CDDS_PREPAINT, CDIS_DISABLED, CDIS_FOCUS, CDIS_HOT, CDIS_SELECTED, CDRF_SKIPDEFAULT,
            EM_SETLIMITTEXT, NMCUSTOMDRAW, NM_CUSTOMDRAW,
        },
        HiDpi::{GetDpiForSystem, GetDpiForWindow},
        Input::KeyboardAndMouse::SetFocus,
    },
};

const PREVIEW: i32 = 103;
const FIELD: i32 = 100;
const LABEL: i32 = 101;
const HEADING: i32 = 102;
type Button = (i32, &'static str);

struct Card<'a> {
    title: &'a str,
    body: &'a str,
    initial: Option<&'a str>,
    date_format: bool,
    buttons: &'a [Button],
    default: i32,
}

fn card_height(scale: Scale, w: i32, h: i32, measure: RECT, prompt: bool) -> (i32, bool) {
    let p = |v| scale.px(v);
    if prompt {
        return (p(236), false);
    }
    let limit = (h - p(210)).clamp(p(66), p(340));
    let scroll = measure.bottom > limit || measure.right > w - p(48);
    let body = if scroll {
        limit
    } else {
        measure.bottom.max(p(20)) + p(4)
    };
    (p(170) + body, scroll)
}

pub fn message(owner: HWND, text: &str, options: u32) -> io::Result<i32> {
    let (title, buttons, default): (_, &[Button], _) = match options & MB_TYPEMASK {
        MB_YESNOCANCEL => (
            "변경 내용을 저장할까요?",
            &[(IDYES, "저장"), (IDNO, "저장 안 함"), (IDCANCEL, "취소")],
            IDYES,
        ),
        _ if options & MB_ICONMASK == MB_ICONERROR => ("오류", &[(IDOK, "닫기")], IDOK),
        _ => ("NoteXX", &[(IDOK, "확인")], IDOK),
    };
    show(
        owner,
        Card {
            title,
            date_format: false,
            body: text,
            initial: None,
            buttons,
            default,
        },
    )
    .map(|r| r.0)
}

pub fn confirm(owner: HWND, title: &str, text: &str, action: &'static str) -> io::Result<bool> {
    let (id, _) = show(
        owner,
        Card {
            title,
            date_format: false,
            body: text,
            initial: None,
            buttons: &[(IDYES, action), (IDCANCEL, "취소")],
            default: IDCANCEL,
        },
    )?;
    Ok(id == IDYES)
}

pub fn date_format(owner: HWND, initial: &str) -> io::Result<Option<String>> {
    let (id, value) = show(
        owner,
        Card {
            title: "시간/날짜 형식 (F5)",
            body: "예시  YYYYMMDD  ·  YYYY-MM-DD HH:mm:ss\r\n비워 두면 시스템 기본값을 사용합니다.",
            initial: Some(initial),
            date_format: true,
            buttons: &[(IDOK, "저장"), (IDCANCEL, "취소")],
            default: IDOK,
        },
    )?;
    Ok((id == IDOK).then_some(value))
}

unsafe fn preview_date(hwnd: HWND) -> bool {
    let mut buf = [0u16; 256];
    let len = GetDlgItemTextW(hwnd, FIELD, buf.as_mut_ptr(), 256) as usize;
    let pattern = String::from_utf16_lossy(&buf[..len]);
    let result = crate::window::current_date_time(pattern.trim());
    let valid = result.is_ok();
    let text = match result {
        Ok(value) => format!("미리 보기  {value}"),
        Err(error) => error.to_string(),
    };
    SetDlgItemTextW(hwnd, PREVIEW, wide(&text).as_ptr());
    windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(
        GetDlgItem(hwnd, IDOK),
        valid as i32,
    );
    valid
}

pub fn prompt(owner: HWND, title: &str, label: &str, initial: &str) -> io::Result<Option<String>> {
    let action = match title {
        "하위 노트북 추가" | "새 노트북" => "만들기",
        "제목 및 본문 검색" => "검색",
        _ => "변경",
    };
    let (id, value) = show(
        owner,
        Card {
            title,
            date_format: false,
            body: label,
            initial: Some(initial),
            buttons: &[(IDOK, action), (IDCANCEL, "취소")],
            default: IDOK,
        },
    )?;
    Ok((id == IDOK).then_some(value))
}

struct State<'a> {
    card: Card<'a>,
    scale: Scale,
    colors: Palette,
    fonts: Fonts,
    width: i32,
    height: i32,
    scroll: bool,
    input: Rect,
    value: Cell<String>,
}

fn show(owner: HWND, card: Card<'_>) -> io::Result<(i32, String)> {
    unsafe {
        let attached = !owner.is_null() && IsWindowVisible(owner) != 0 && IsIconic(owner) == 0;
        let owner = if attached { owner } else { null_mut() };
        let scale = Scale(if attached {
            GetDpiForWindow(owner)
        } else {
            GetDpiForSystem()
        } as i32);
        let p = |v| scale.px(v);
        let colors = crate::frame::palette(owner, crate::frame::dark(owner));
        let fonts = Fonts::new(scale);
        let mut bounds = RECT::default();
        if attached {
            GetWindowRect(owner, &mut bounds);
        } else {
            SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut bounds as *mut RECT).cast(), 0);
        }
        let w = bounds.right - bounds.left;
        let h = bounds.bottom - bounds.top;
        let width = (w - p(40)).clamp(p(340), p(432));
        let mut measure = RECT {
            right: width - p(50),
            ..Default::default()
        };
        let dc = GetDC(owner);
        let old = SelectObject(dc, fonts.text);
        DrawTextW(
            dc,
            wide(card.body).as_ptr(),
            -1,
            &mut measure,
            DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL,
        );
        SelectObject(dc, old);
        ReleaseDC(owner, dc);
        let (height, scroll) = card_height(scale, width, h, measure, card.initial.is_some());
        let height = if card.date_format { p(314) } else { height };
        let input = Rect::new(
            p(24),
            p(if card.date_format { 124 } else { 96 }),
            width - p(48),
            p(40),
        );
        let state = State {
            card,
            scale,
            colors,
            fonts,
            width,
            height,
            scroll,
            input,
            value: Cell::new(String::new()),
        };
        let instance = GetModuleHandleW(null());
        let shade = if attached {
            let mut client = RECT::default();
            GetClientRect(owner, &mut client);
            let win = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_NOACTIVATE,
                w!("STATIC"),
                null(),
                WS_CHILD | SS_OWNERDRAW,
                0,
                0,
                client.right,
                client.bottom,
                owner,
                null_mut(),
                instance,
                null(),
            );
            if !win.is_null() {
                SetLayeredWindowAttributes(win, 0, 105, LWA_ALPHA);
                SetWindowPos(
                    win,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                UpdateWindow(win);
            }
            win
        } else {
            null_mut()
        };
        // DWORD-aligned DLGTEMPLATE, no menu, class, caption or predefined controls.
        let template = [WS_POPUP | WS_CLIPCHILDREN, 0, 0, 0, 0, 0];
        let result = DialogBoxIndirectParamW(
            instance,
            template.as_ptr().cast(),
            owner,
            Some(procedure),
            &state as *const State as isize,
        );
        let error = io::Error::last_os_error();
        if !shade.is_null() {
            DestroyWindow(shade);
        }
        match result {
            -1 => Err(error),
            -2 => Err(io::Error::other("대화상자를 열 수 없습니다.")),
            _ => Ok((result as i32, state.value.into_inner())),
        }
    }
}

unsafe fn init(hwnd: HWND, s: &State) -> bool {
    let p = |v| s.scale.px(v);
    let (w, h) = (s.width, s.height);
    let mut bounds = RECT::default();
    let owner = GetWindow(hwnd, GW_OWNER);
    if owner.is_null() {
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut bounds as *mut RECT).cast(), 0);
    } else {
        GetWindowRect(owner, &mut bounds);
    }
    SetWindowTextW(hwnd, wide(s.card.title).as_ptr());
    SetWindowPos(
        hwnd,
        HWND_TOP,
        (bounds.left + bounds.right - w) / 2,
        (bounds.top + bounds.bottom - h) / 2,
        w,
        h,
        SWP_NOACTIVATE,
    );
    let region = CreateRoundRectRgn(0, 0, w + 1, h + 1, p(16), p(16));
    if !region.is_null() && SetWindowRgn(hwnd, region, 0) == 0 {
        DeleteObject(region);
    }
    let instance: HINSTANCE = GetModuleHandleW(null());
    let control = |class, id: i32, text: &str, flags, r: Rect, font: HFONT| {
        let child = CreateWindowExW(
            0,
            class,
            wide(text).as_ptr(),
            WS_VISIBLE | WS_CHILD | flags,
            r.x,
            r.y,
            r.w,
            r.h,
            hwnd,
            id as HMENU,
            instance,
            null(),
        );
        if !child.is_null() {
            SendMessageW(child, WM_SETFONT, font as usize, 0);
        }
        child
    };
    if control(
        w!("STATIC"),
        HEADING,
        s.card.title,
        SS_NOPREFIX,
        Rect::new(p(24), p(20), w - p(48), p(38)),
        s.fonts.title,
    )
    .is_null()
    {
        return false;
    }
    let body = Rect::new(
        p(24),
        p(70),
        w - p(48),
        if s.card.date_format {
            p(50)
        } else if s.card.initial.is_some() {
            p(22)
        } else {
            h - p(170)
        },
    );
    let label = if s.scroll {
        let text = s.card.body.replace("\r\n", "\n").replace('\n', "\r\n");
        control(
            w!("EDIT"),
            LABEL,
            &text,
            WS_TABSTOP | WS_VSCROLL | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32,
            body,
            s.fonts.text,
        )
    } else {
        control(
            w!("STATIC"),
            LABEL,
            s.card.body,
            SS_NOPREFIX,
            body,
            s.fonts.text,
        )
    };
    if label.is_null() {
        return false;
    }
    let mut focus = null_mut();
    if let Some(initial) = s.card.initial {
        focus = control(
            w!("EDIT"),
            FIELD,
            initial,
            WS_TABSTOP | ES_AUTOHSCROLL as u32,
            s.input.inset(p(11), p(10)),
            s.fonts.text,
        );
        if focus.is_null() {
            return false;
        }
        SendMessageW(focus, EM_SETLIMITTEXT, 240, 0);
        SendMessageW(focus, EM_SETSEL, 0, -1);
    }
    if s.card.date_format
        && control(
            w!("STATIC"),
            PREVIEW,
            "",
            SS_NOPREFIX,
            Rect::new(p(24), p(176), w - p(48), p(56)),
            s.fonts.text,
        )
        .is_null()
    {
        return false;
    }
    let count = s.card.buttons.len() as i32;
    let bw = (w - p(48) - p(8) * (count - 1)) / count;
    for (i, &(id, text)) in s.card.buttons.iter().enumerate() {
        let r = Rect::new(p(24) + i as i32 * (bw + p(8)), h - p(56), bw, p(36));
        let style = if id == s.card.default {
            BS_DEFPUSHBUTTON
        } else {
            BS_PUSHBUTTON
        };
        let b = control(
            w!("BUTTON"),
            id,
            text,
            WS_TABSTOP | style as u32,
            r,
            s.fonts.text,
        );
        if b.is_null() {
            return false;
        }
        if id == s.card.default && focus.is_null() {
            focus = b;
        }
    }
    SendMessageW(hwnd, DM_SETDEFID, s.card.default as usize, 0);
    SetFocus(focus);
    true
}

unsafe fn rounded(dc: HDC, r: Rect, radius: i32, color: u32) {
    SetDCBrushColor(dc, color);
    RoundRect(dc, r.x, r.y, r.right(), r.bottom(), radius * 2, radius * 2);
}
unsafe fn prepare(dc: HDC) {
    SelectObject(dc, GetStockObject(NULL_PEN));
    SelectObject(dc, GetStockObject(DC_BRUSH));
    SetBkMode(dc, TRANSPARENT as i32);
}
unsafe fn draw_button(s: &State, draw: &NMCUSTOMDRAW) {
    let dc = draw.hdc;
    let id = draw.hdr.idFrom as i32;
    let Some(&(_, label)) = s.card.buttons.iter().find(|b| b.0 == id) else {
        return;
    };
    let saved = SaveDC(dc);
    prepare(dc);
    let c = s.colors;
    let p = |v| s.scale.px(v);
    let r = Rect::new(0, 0, draw.rc.right, draw.rc.bottom);
    let flag = |mask| draw.uItemState & mask != 0;
    let primary = id == s.card.default;
    let (bg, fg) = if flag(CDIS_DISABLED) {
        (c.pressed, c.muted)
    } else if primary {
        (if flag(CDIS_SELECTED) { c.ink } else { c.accent }, c.paper)
    } else {
        (
            if flag(CDIS_SELECTED) {
                c.pressed
            } else if flag(CDIS_HOT | CDIS_FOCUS) {
                c.hover
            } else {
                c.paper
            },
            c.ink,
        )
    };
    SetDCBrushColor(dc, c.base);
    FillRect(dc, &r.raw(), GetStockObject(DC_BRUSH));
    rounded(dc, r, p(5), if primary { bg } else { c.line });
    rounded(dc, r.inset(1, 1), p(5), bg);
    SetTextColor(dc, fg);
    SelectObject(dc, s.fonts.text);
    DrawTextW(
        dc,
        wide(label).as_ptr(),
        -1,
        &mut r.raw(),
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    RestoreDC(dc, saved);
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    if msg == WM_INITDIALOG {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, lp);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
    if ptr.is_null() {
        return 0;
    }
    // The immutable state outlives DialogBox and all its reentrant callbacks.
    let s = &*ptr;
    let c = s.colors;
    let p = |v| s.scale.px(v);
    match msg {
        WM_INITDIALOG => {
            if !init(hwnd, s) {
                EndDialog(hwnd, -2);
            } else if s.card.date_format {
                preview_date(hwnd);
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let saved = SaveDC(dc);
            prepare(dc);
            let full = Rect::new(0, 0, s.width, s.height);
            SetDCBrushColor(dc, c.line);
            FillRect(dc, &full.raw(), GetStockObject(DC_BRUSH));
            rounded(dc, full.inset(1, 1), p(8), c.base);
            IntersectClipRect(dc, 0, 0, s.width, s.height - p(76));
            rounded(
                dc,
                Rect::new(1, 1, s.width - 2, s.height - p(64)),
                p(8),
                c.paper,
            );
            if s.card.initial.is_some() {
                let focused = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus()
                    == GetDlgItem(hwnd, FIELD);
                rounded(dc, s.input, p(5), c.line);
                rounded(dc, s.input.inset(1, 1), p(5), c.field);
                let r = s.input;
                rounded(
                    dc,
                    Rect::new(r.x + p(2), r.bottom() - p(2), r.w - p(4), p(2)),
                    1,
                    if focused { c.accent } else { c.muted },
                );
            }
            RestoreDC(dc, saved);
            EndPaint(hwnd, &ps);
            1
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
            let dc = wp as HDC;
            let id = GetDlgCtrlID(lp as HWND);
            let bg = if id == FIELD { c.field } else { c.paper };
            SetTextColor(dc, if id == LABEL { c.dim } else { c.ink });
            SetBkColor(dc, bg);
            SetDCBrushColor(dc, bg);
            GetStockObject(DC_BRUSH) as isize
        }
        WM_NOTIFY if lp != 0 => {
            let header = &*(lp as *const windows_sys::Win32::UI::Controls::NMHDR);
            if header.code == NM_CUSTOMDRAW {
                let draw = &*(lp as *const NMCUSTOMDRAW);
                if draw.dwDrawStage == CDDS_PREPAINT {
                    draw_button(s, draw);
                    SetWindowLongPtrW(hwnd, DWLP_MSGRESULT as i32, CDRF_SKIPDEFAULT as isize);
                    return 1;
                }
            }
            0
        }
        WM_COMMAND => {
            let id = wp as u16 as i32;
            if id == FIELD {
                if s.card.date_format && (wp >> 16) as u32 == EN_CHANGE {
                    preview_date(hwnd);
                }
                InvalidateRect(hwnd, &s.input.raw(), 0);
                return 1;
            }
            if id != IDCANCEL && !s.card.buttons.iter().any(|b| b.0 == id) {
                return 0;
            }
            if id == IDOK && s.card.initial.is_some() {
                let mut buf = [0u16; 256];
                let len = GetDlgItemTextW(hwnd, FIELD, buf.as_mut_ptr(), 256) as usize;
                let Ok(text) = String::from_utf16(&buf[..len]) else {
                    return 1;
                };
                if s.card.date_format {
                    if !preview_date(hwnd) {
                        return 1;
                    }
                    s.value.set(text.trim().to_owned());
                } else {
                    s.value.set(text);
                }
            }
            EndDialog(hwnd, id as isize);
            1
        }
        WM_CLOSE => {
            EndDialog(hwnd, IDCANCEL as isize);
            1
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_messages_scroll_inside_small_windows_at_each_scale() {
        for dpi in [96, 120, 144, 192] {
            let s = Scale(dpi);
            for (width, height, expected) in [(280, 24, false), (800, 24, true), (300, 800, true)] {
                let measure = RECT {
                    right: s.px(width),
                    bottom: s.px(height),
                    ..Default::default()
                };
                let (h, scroll) = card_height(s, s.px(432), s.px(330), measure, false);
                assert_eq!(scroll, expected);
                assert!(h <= s.px(290));
            }
        }
    }
}
