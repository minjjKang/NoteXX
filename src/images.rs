use crate::document::wide;
use std::{
    fs, io,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::OnceLock,
};
use windows_sys::{
    core::GUID,
    Win32::{
        Foundation::HWND,
        Graphics::GdiPlus::{
            GdipCreateBitmapFromHBITMAP, GdipDisposeImage, GdipSaveImageToFile, GdiplusStartup,
            GdiplusStartupInput, GpImage, Status,
        },
        System::DataExchange::*,
    },
};

pub fn available() -> bool {
    unsafe { windows_sys::Win32::System::DataExchange::IsClipboardFormatAvailable(2) != 0 }
}
fn init() -> io::Result<()> {
    static TOKEN: OnceLock<usize> = OnceLock::new();
    let token = TOKEN.get_or_init(|| unsafe {
        let mut v = 0;
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        if GdiplusStartup(&mut v, &input, null_mut()) == 0 {
            v
        } else {
            0
        }
    });
    if *token == 0 {
        return Err(io::Error::other("이미지 처리를 시작하지 못했습니다."));
    }
    Ok(())
}
#[cfg(test)]
fn folder() -> io::Result<PathBuf> {
    Ok(std::env::temp_dir().join(format!("NoteXX-image-test-{}", std::process::id())))
}
#[cfg(not(test))]
fn folder() -> io::Result<PathBuf> {
    Ok(PathBuf::from(
        std::env::var_os("LOCALAPPDATA")
            .ok_or_else(|| io::Error::other("LOCALAPPDATA를 찾을 수 없습니다."))?,
    )
    .join("NoteXX")
    .join("Images"))
}
struct Image(*mut GpImage);
impl Drop for Image {
    fn drop(&mut self) {
        unsafe {
            GdipDisposeImage(self.0);
        }
    }
}
fn valid(status: Status) -> io::Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::other("이미지를 읽거나 저장할 수 없습니다."))
    }
}
impl Image {
    fn save(&self, dir: &Path) -> io::Result<String> {
        fs::create_dir_all(dir)?;
        let mut id = GUID::default();
        if unsafe { windows_sys::Win32::System::Com::CoCreateGuid(&mut id) } < 0 {
            return Err(io::Error::other("이미지 이름을 만들 수 없습니다."));
        }
        let encoder = GUID::from_u128(0x557cf406_1a04_11d3_9a73_0000f81ef32e);
        let name = format!(
            "{:08x}{:04x}{:04x}{:016x}.png",
            id.data1,
            id.data2,
            id.data3,
            u64::from_be_bytes(id.data4)
        );
        let file = dir.join(&name);
        let path = wide(&file.to_string_lossy());
        valid(unsafe { GdipSaveImageToFile(self.0, path.as_ptr(), &encoder, null()) })?;
        Ok(format!("![이미지](notexx-image:{name})"))
    }
}
pub fn paste(hwnd: HWND) -> io::Result<String> {
    init()?;
    let mut bitmap = null_mut();
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return Err(io::Error::last_os_error());
        }
        let h = GetClipboardData(2);
        let status = if h.is_null() {
            -1
        } else {
            GdipCreateBitmapFromHBITMAP(h, null_mut(), &mut bitmap)
        };
        CloseClipboard();
        valid(status)?;
    }
    Image(bitmap.cast()).save(&folder()?)
}

pub const BUDGET: usize = 16 * 1024 * 1024;
pub const GAP: i32 = 90; // twips

// The optional fragment belongs to one occurrence, never to the filename.
fn resolve(uri: &str) -> Option<(PathBuf, Option<u32>)> {
    let name = uri.strip_prefix("notexx-image:")?;
    let (name, width) = match name.split_once("#width=") {
        Some((name, n)) => (name, Some(n.parse::<u32>().ok()?.clamp(1, 16384))),
        None => (name, None),
    };
    let id = name.strip_suffix(".png")?;
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some((folder().ok()?.join(name), width))
}

#[derive(Clone, Debug)]
pub struct Link {
    pub uri: String,
    pub offset: Option<usize>,
}
impl Link {
    pub fn new(uri: &str, source: &str, range: std::ops::Range<usize>) -> Self {
        let offset = source[range.clone()]
            .rfind("](")
            .map(|i| range.start + i + 2)
            .filter(|&i| source[i..range.end].starts_with(uri));
        Self {
            uri: uri.into(),
            offset,
        }
    }
    pub fn resized(&self, width: Option<i32>) -> String {
        let base = self.uri.split('#').next().unwrap();
        match width {
            Some(w) => format!("{base}#width={w}"),
            None => base.into(),
        }
    }
    pub fn open_folder(&self) -> io::Result<()> {
        use windows_sys::Win32::{
            System::Com::CoTaskMemFree,
            UI::Shell::{ILCreateFromPathW, SHOpenFolderAndSelectItems},
        };
        let (file, _) = resolve(&self.uri).ok_or_else(missing)?;
        if fs::symlink_metadata(&file)?.is_file() {
            unsafe {
                let item = ILCreateFromPathW(wide(&file.to_string_lossy()).as_ptr());
                if !item.is_null() {
                    let result = SHOpenFolderAndSelectItems(item, 0, null(), 0);
                    CoTaskMemFree(item.cast());
                    if result >= 0 {
                        return Ok(());
                    }
                }
            }
        }
        Err(io::Error::other("이미지 위치를 열 수 없습니다."))
    }
    fn original_bitmap(&self) -> io::Result<windows_sys::Win32::Graphics::Gdi::HBITMAP> {
        use windows_sys::Win32::Graphics::GdiPlus::GdipCreateHBITMAPFromBitmap;
        let (file, _) = resolve(&self.uri).ok_or_else(missing)?;
        let mut budget = BUDGET;
        let (image, _, _) = load(&file, &mut budget).ok_or_else(missing)?;
        unsafe {
            let mut bitmap = null_mut();
            valid(GdipCreateHBITMAPFromBitmap(
                image.0.cast(),
                &mut bitmap,
                0xffffffff,
            ))?;
            Ok(bitmap)
        }
    }
    pub fn copy(&self, hwnd: HWND) -> io::Result<()> {
        use windows_sys::Win32::Graphics::Gdi::DeleteObject;
        let bitmap = self.original_bitmap()?;
        unsafe {
            if OpenClipboard(hwnd) != 0 {
                let ok = EmptyClipboard() != 0 && !SetClipboardData(2, bitmap).is_null();
                CloseClipboard();
                if ok {
                    return Ok(());
                }
            }
            DeleteObject(bitmap);
        }
        Err(io::Error::other("이미지를 복사할 수 없습니다."))
    }
}
fn missing() -> io::Error {
    io::Error::other("이미지 파일을 읽을 수 없습니다.")
}

pub struct Picture {
    pub tw: i32,
    pub th: i32,
    pub cost: usize,
    dib: Vec<u8>,
}
pub fn picture(uri: &str, width: i32, budget: &mut usize) -> Option<Picture> {
    let (path, requested) = resolve(uri)?;
    encode(&path, width, requested, budget)
}
fn load(path: &Path, budget: &mut usize) -> Option<(Image, u32, u32)> {
    use windows_sys::Win32::Graphics::GdiPlus::GdipCreateBitmapFromFile;
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > *budget as u64 {
        return None;
    }
    *budget -= meta.len() as usize;
    let bytes = fs::read(path).ok()?;
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.get(12..16)? != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?);
    let h = u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?);
    if w == 0 || h == 0 || w > 16384 || h > 16384 || w * h > 32000000 {
        return None;
    }
    init().ok()?;
    let mut raw = null_mut();
    valid(unsafe { GdipCreateBitmapFromFile(wide(&path.to_string_lossy()).as_ptr(), &mut raw) })
        .ok()?;
    Some((Image(raw.cast()), w, h))
}
fn encode(path: &Path, width: i32, requested: Option<u32>, budget: &mut usize) -> Option<Picture> {
    use windows_sys::Win32::Graphics::GdiPlus::{
        BitmapData, GdipBitmapLockBits, GdipBitmapUnlockBits, GdipGetImageThumbnail, Rect,
    };
    let before = *budget;
    let (original, w, h) = load(path, budget)?;
    let tw = (requested.unwrap_or(w) * 15)
        .min(width.max(1) as u32)
        .min(13500 * w / h)
        .max(1);
    let th = (tw * h / w).max(1);
    let (w, h) = (
        (tw / 10).clamp(1, w.min(1600)),
        (th / 10).clamp(1, h.min(1600)),
    );
    let stride = (w * 3 + 3) & !3;
    let size = stride * h;
    *budget = budget.checked_sub(size as usize)?;
    let mut small = null_mut();
    valid(unsafe { GdipGetImageThumbnail(original.0, w, h, &mut small, 0, null_mut()) }).ok()?;
    let thumb = Image(small);
    let mut bits = BitmapData::default();
    let rect = Rect {
        X: 0,
        Y: 0,
        Width: w as i32,
        Height: h as i32,
    };
    valid(unsafe { GdipBitmapLockBits(thumb.0.cast(), &rect, 1, 0x21808, &mut bits) }).ok()?;
    let mut bytes = Vec::with_capacity(size as usize + 40);
    for v in [40, w, h, 24 << 16 | 1, 0, size, 0, 0, 0, 0] {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    for y in (0..h).rev() {
        let row = unsafe {
            bits.Scan0
                .cast::<u8>()
                .offset(y as isize * bits.Stride as isize)
        };
        bytes.extend_from_slice(unsafe { std::slice::from_raw_parts(row, w as usize * 3) });
        bytes.resize(bytes.len() + (stride - w * 3) as usize, 0);
    }
    unsafe {
        GdipBitmapUnlockBits(thumb.0.cast(), &mut bits);
    }
    Some(Picture {
        tw: tw as i32,
        th: th as i32,
        cost: before - *budget,
        dib: bytes,
    })
}
impl Picture {
    pub unsafe fn draw(&self, dc: windows_sys::Win32::Graphics::Gdi::HDC, r: crate::layout::Rect) {
        use windows_sys::Win32::Graphics::Gdi::*;
        let (w, h) = self.size();
        let mode = SetStretchBltMode(dc, HALFTONE);
        StretchDIBits(
            dc,
            r.x,
            r.y,
            r.w,
            r.h,
            0,
            0,
            w,
            h,
            self.dib.as_ptr().add(40).cast(),
            self.dib.as_ptr().cast(),
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        SetStretchBltMode(dc, mode);
    }
    fn size(&self) -> (i32, i32) {
        (
            i32::from_le_bytes(self.dib[4..8].try_into().unwrap()),
            i32::from_le_bytes(self.dib[8..12].try_into().unwrap()),
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Graphics::GdiPlus::GdipCreateBitmapFromFile;

    fn sample() -> (String, PathBuf) {
        init().unwrap();
        let mut raw = null_mut();
        valid(unsafe { GdipCreateBitmapFromFile(wide("assets/notexx.png").as_ptr(), &mut raw) })
            .unwrap();
        let dir = folder().unwrap();
        let link = Image(raw.cast()).save(&dir).unwrap();
        let name = link.split_once(':').unwrap().1.trim_end_matches(')');
        let file = dir.join(name);
        (link, file)
    }

    #[test]
    fn local_png_roundtrip() {
        assert!(picture("notexx-image:../other.png", 3000, &mut 1000).is_none());
        let (link, file) = sample();
        assert!(fs::read(&file).unwrap().starts_with(b"\x89PNG"));
        let rendered = crate::markdown::render(&link, false, 3200);
        assert!(!rendered.images.is_empty() && !rendered.rtf.contains(r"\pict"));
        let mut image = rendered.images[0].0.clone();
        image.uri = image.resized(Some(40));
        let bitmap = image.original_bitmap().unwrap();
        unsafe {
            use windows_sys::Win32::Graphics::Gdi::{DeleteObject, GetObjectW, BITMAP};
            let mut info = BITMAP::default();
            let result = GetObjectW(
                bitmap,
                std::mem::size_of::<BITMAP>() as i32,
                (&mut info as *mut BITMAP).cast(),
            );
            DeleteObject(bitmap);
            assert_ne!(result, 0);
            assert_eq!(info.bmWidth, load(&file, &mut 8000000).unwrap().1 as i32);
        }
        fs::remove_file(file).unwrap();
        let _ = fs::remove_dir(folder().unwrap());
        assert!(crate::markdown::render(&link, false, 3200)
            .images
            .is_empty());
    }
    #[test]
    fn reset_reserves_space_between_text_and_the_link_at_each_zoom() {
        use crate::{command::View, edit::Edit};
        let _guard = crate::edit::test_ui();
        let (original, file) = sample();
        let small = original.replace(".png)", ".png#width=48)");
        let (_data, mut w) = crate::window::tests::test_pro();
        let ed = w.source();
        let scale = w.frame.scale.get();
        for (view, zoom) in [
            (View::Styled, 100),
            (View::Styled, 150),
            (View::Split, 125),
            (View::Preview, 100),
        ] {
            w.set_view(View::Write).unwrap();
            w.quick_zoom(zoom);
            ed.select(0, -1);
            ed.replace(&format!("앞 문장\r{small}\r뒷 문장"));
            ed.select(0, 0);
            w.set_view(view).unwrap();
            let target = if view == View::Styled {
                ed
            } else {
                Edit(w.frame.preview.get())
            };
            let layout = || {
                let mut result = None;
                w.frame
                    .pictures
                    .borrow()
                    .visit(scale, zoom, |link, r, _, band| {
                        result = Some((link.clone(), r, band));
                        true
                    });
                result.unwrap_or_else(|| panic!("missing image in {view:?} at {zoom}%"))
            };
            let (link, before, _) = layout();
            w.resize_image(&link, None).unwrap();
            let (_, after, band) = layout();
            assert!(after.h > before.h);
            assert!(band.y > target.point(0).y);
            assert!(after.y > band.y && after.bottom() < band.bottom());
            let text = target.text().unwrap();
            let following = if view == View::Styled {
                "!["
            } else {
                "뒷 문장"
            };
            let cp = text[..text.find(following).unwrap()].encode_utf16().count() as i32;
            assert_eq!(target.point(cp).y, band.y);
            // Native character hit testing below the reserved strip must
            // reach the actual link/text, even when a long URL wraps.
            let pt = windows_sys::Win32::Foundation::POINT {
                x: target.point(cp).x,
                y: band.bottom() + scale.px(5),
            };
            assert_eq!(target.char_at(pt), cp);

            assert_eq!(ed.text().unwrap(), format!("앞 문장\r{original}\r뒷 문장"));
        }
        fs::remove_file(file).unwrap();
    }
    #[test]
    fn image_interactions_in_all_preview_modes() {
        use crate::{
            command::{Cmd, View},
            edit::Edit,
            event::{self, Event},
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let _guard = crate::edit::test_ui();
        let (original, file) = sample();
        let (_data, mut w) = crate::window::tests::test_pro();
        let ed = w.source();
        let link = original.replace(".png)", ".png#width=120)");
        let text = format!("# 제목 💡\r**굵게**와 [링크](url)\r\r{link} {link}\r끝");
        ed.replace(&text);
        ed.saved();
        let mut cfg = w.frame.screen.borrow().settings;
        cfg.hide_markdown = true;
        w.preferences(cfg, false).unwrap();
        let scale = w.frame.scale.get();
        let coords = |x: i32, y: i32| (y as isize) << 16 | x as isize;
        for view in [View::Styled, View::Split, View::Preview] {
            w.set_view(view).unwrap();
            let target = if view == View::Styled {
                ed
            } else {
                Edit(w.frame.preview.get())
            };
            let mut items = Vec::new();
            w.frame
                .pictures
                .borrow()
                .visit(scale, 100, |link, r, _, _| {
                    items.push((link.clone(), r));
                    false
                });
            assert_eq!(items.len(), 2, "{view:?} {items:?}");
            let (image, r) = &items[1];
            assert!((r.w - scale.px(120)).abs() <= 1);
            assert!(items[0].1.bottom() < r.y);
            let before = target.selection();
            for x in [r.mid_x(), r.right() + scale.px(12)] {
                let pt = coords(x, r.mid_y());
                unsafe {
                    SendMessageW(target.0, WM_LBUTTONDOWN, 1, pt);
                    SendMessageW(target.0, WM_LBUTTONUP, 0, pt);
                    SendMessageW(target.0, WM_LBUTTONDBLCLK, 1, pt);
                    SendMessageW(target.0, WM_LBUTTONUP, 0, pt);
                }
                assert_eq!(target.selection(), before);
            }
            unsafe {
                let down = coords(r.right() - 3, r.bottom() - 3);
                let up = coords(r.right() - 3 - scale.px(30), r.bottom() - 3);
                SendMessageW(target.0, WM_RBUTTONDOWN, 2, down);
                SendMessageW(target.0, WM_RBUTTONUP, 0, down);
                SendMessageW(target.0, WM_LBUTTONDOWN, 1, down);
                SendMessageW(target.0, WM_MOUSEMOVE, 1, up);
                SendMessageW(target.0, WM_LBUTTONUP, 0, up);
            }
            let (mut menu, mut resize) = (false, None);
            while let Some((owner, ev)) = event::pop() {
                if owner == w.hwnd() {
                    match ev {
                        Event::ImageMenu(clicked, _) => menu = clicked.offset == image.offset,
                        Event::ImageResize(clicked, width) => resize = Some((clicked, width)),
                        _ => (),
                    }
                }
            }
            assert!(menu);
            let (clicked, width) = resize.unwrap();
            assert_eq!(clicked.offset, image.offset);
            assert!((width - 90).abs() <= 1);
            w.resize_image(&clicked, Some(width)).unwrap();
            assert_eq!(
                ed.text().unwrap(),
                format!(
                    "# 제목 💡\r**굵게**와 [링크](url)\r\r{link} {}\r끝",
                    link.replace("width=120", &format!("width={width}"))
                )
            );
            items.clear();
            w.frame
                .pictures
                .borrow()
                .visit(scale, 100, |link, r, _, _| {
                    items.push((link.clone(), r));
                    false
                });
            assert!(items[1].1.w < items[0].1.w);
            w.edit_command(Cmd::Undo).unwrap();
            w.content_changed(ed.0);
            assert_eq!(ed.text().unwrap(), text);
        }
        w.set_view(View::Styled).unwrap();
        ed.select(0, -1);
        ed.replace(&original);
        w.content_changed(ed.0);
        // The final paragraph has no explicit CR to anchor the image.
        let mut cfg = w.frame.screen.borrow().settings;
        cfg.hide_markdown = false;
        w.preferences(cfg, false).unwrap();
        let mut last = None;
        w.frame
            .pictures
            .borrow()
            .visit(scale, 100, |image, r, _, _| {
                last = Some((image.clone(), r));
                true
            });
        let (image, r) = last.unwrap();
        assert!(r.y > ed.point(0).y);
        assert!(r.w > scale.px(120));
        w.resize_image(&image, Some(120)).unwrap();
        assert_eq!(ed.text().unwrap(), link);
        let mut current = None;
        w.frame
            .pictures
            .borrow()
            .visit(scale, 100, |image, _, _, _| {
                current = Some(image.clone());
                true
            });
        w.resize_image(&current.unwrap(), None).unwrap();
        assert_eq!(ed.text().unwrap(), original);
        for view in [View::Styled, View::Split, View::Preview] {
            w.set_view(view).unwrap();
            let mut found = false;
            w.frame.pictures.borrow().visit(scale, 100, |_, _, _, _| {
                found = true;
                true
            });
            assert!(found, "standalone image in {view:?}");
        }
        w.set_view(View::Write).unwrap();
        assert!(!w.frame.pictures.borrow().active(ed));
        drop(w);
        fs::remove_file(file).unwrap();
    }
}
