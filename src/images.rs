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

// Only app-created filenames. Never resolve arbitrary file or network URLs.
pub fn picture(uri: &str, width: i32, budget: &mut usize) -> Option<String> {
    let name = uri.strip_prefix("notexx-image:")?;
    let id = name.strip_suffix(".png")?;
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    encode(&folder().ok()?.join(name), width, budget)
}
fn encode(path: &Path, width: i32, budget: &mut usize) -> Option<String> {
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
    let tw = (w * 15).min(width.max(1) as u32).min(13500 * w / h).max(1);
    let th = (tw * h / w).max(1);
    use windows_sys::Win32::Graphics::GdiPlus::{
        BitmapData, GdipBitmapLockBits, GdipBitmapUnlockBits, GdipCreateBitmapFromFile,
        GdipGetImageThumbnail, Rect,
    };
    init().ok()?;
    let mut raw = null_mut();
    valid(unsafe { GdipCreateBitmapFromFile(wide(&path.to_string_lossy()).as_ptr(), &mut raw) })
        .ok()?;
    let original = Image(raw.cast());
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
    let mut out = format!(
        r"{{\pict\dibitmap0\wbmbitspixel24\wbmplanes1\wbmwidthbytes{stride}\picw{w}\pich{h}\picwgoal{tw}\pichgoal{th} "
    );
    out.reserve(bytes.len() * 2 + 1);
    const HEX: &[u8] = b"0123456789abcdef";
    for b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 15) as usize] as char);
    }
    out.push('}');
    Some(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_png_roundtrip() {
        use windows_sys::Win32::Graphics::GdiPlus::GdipCreateBitmapFromFile;
        assert!(picture("notexx-image:../other.png", 3000, &mut 1000).is_none());
        init().unwrap();
        let mut raw = null_mut();
        valid(unsafe { GdipCreateBitmapFromFile(wide("assets/notexx.png").as_ptr(), &mut raw) })
            .unwrap();
        let dir = folder().unwrap();
        let link = Image(raw.cast()).save(&dir).unwrap();
        let name = link.split_once(':').unwrap().1.trim_end_matches(')');
        let file = dir.join(name);
        assert!(fs::read(&file).unwrap().starts_with(b"\x89PNG"));
        let rendered = crate::markdown::render(&link, false, 3200);
        assert!(rendered.has_image && rendered.rtf.contains(r"\dibitmap0"));
        fs::remove_file(file).unwrap();
        let _ = fs::remove_dir(dir);
        assert!(!crate::markdown::render(&link, false, 3200).has_image);
    }
    #[test]
    fn picture_in_native_preview() {
        let _guard = crate::edit::test_ui();
        unsafe {
            windows_sys::Win32::System::Ole::OleInitialize(null());
        }
        crate::edit::load_library().unwrap();
        let window = crate::window::tests::test_window();
        let ed = crate::edit::Edit::create(window.hwnd(), true).unwrap();
        let pic = encode(Path::new("assets/notexx.png"), 3200, &mut 8000000).unwrap();
        ed.set_preview(
            &format!(r"{{\rtf1\ansi A{pic}B}}"),
            0,
            Default::default(),
            &[],
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(ed.len(), 3);
        assert!(
            ed.point(2).x - ed.point(1).x > 100,
            "image width {}",
            ed.point(2).x - ed.point(1).x
        );
        drop(window);
        unsafe {
            windows_sys::Win32::System::Ole::OleUninitialize();
        }
    }
}
