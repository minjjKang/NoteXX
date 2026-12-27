//! Disk format and lossless conversions. Internally Rich Edit uses one CR per paragraph.
#[cfg(windows)]
use std::{ffi::OsStr, os::windows::ffi::OsStrExt, ptr::null};
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
    time::SystemTime,
};
#[cfg(windows)]
use windows_sys::Win32::{
    Globalization::{
        MultiByteToWideChar, WideCharToMultiByte, MB_ERR_INVALID_CHARS, WC_NO_BEST_FIT_CHARS,
    },
    Storage::FileSystem::{MoveFileExW, ReplaceFileW, MOVEFILE_WRITE_THROUGH},
};

#[cfg(target_os = "macos")]
use crate::macos::encode_korean;

pub const MAX_BYTES: usize = 64 * 1024 * 1024;

#[cfg(windows)]
pub fn wide_os(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}
#[cfg(windows)]
pub fn wide(s: &str) -> Vec<u16> {
    wide_os(OsStr::new(s))
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
#[cfg_attr(target_os = "macos", derive(serde::Serialize, serde::Deserialize))]
pub enum Encoding {
    #[default]
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Korean,
}
impl Encoding {
    pub const ALL: [Self; 5] = [
        Self::Utf8,
        Self::Utf8Bom,
        Self::Utf16Le,
        Self::Utf16Be,
        Self::Korean,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Korean => "한국어 (CP949)",
        }
    }
    fn decode(bytes: &[u8]) -> io::Result<(Self, String)> {
        use Encoding::*;
        if bytes.starts_with(&[0xff, 0xfe, 0, 0]) || bytes.starts_with(&[0, 0, 0xfe, 0xff]) {
            return Err(invalid("UTF-32 파일은 지원하지 않습니다."));
        }
        let (encoding, data) = if let Some(data) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
            (Utf8Bom, data)
        } else if let Some(data) = bytes.strip_prefix(&[0xff, 0xfe]) {
            (Utf16Le, data)
        } else if let Some(data) = bytes.strip_prefix(&[0xfe, 0xff]) {
            (Utf16Be, data)
        } else if std::str::from_utf8(bytes).is_ok() {
            (Utf8, bytes)
        } else {
            (Korean, bytes)
        };
        let text = match encoding {
            Utf8 | Utf8Bom => std::str::from_utf8(data)
                .map_err(|_| invalid("잘못된 UTF-8 문서입니다."))?
                .to_owned(),
            Utf16Le | Utf16Be => {
                if data.len() % 2 != 0 {
                    return Err(invalid("잘린 UTF-16 문서입니다."));
                }
                let words = data.chunks_exact(2).map(|b| {
                    if encoding == Utf16Le {
                        u16::from_le_bytes([b[0], b[1]])
                    } else {
                        u16::from_be_bytes([b[0], b[1]])
                    }
                });
                char::decode_utf16(words)
                    .collect::<Result<String, _>>()
                    .map_err(|_| invalid("잘못된 UTF-16 문서입니다."))?
            }
            Korean => {
                let error = || {
                    invalid("읽을 수 없는 인코딩입니다. UTF-8, UTF-16(BOM), CP949를 지원합니다.")
                };
                #[cfg(target_os = "macos")]
                let result = crate::macos::decode_korean(data).ok_or_else(error)?;
                #[cfg(windows)]
                let result = {
                    let mut buf = vec![0u16; data.len()];
                    let len = unsafe {
                        MultiByteToWideChar(
                            949,
                            MB_ERR_INVALID_CHARS,
                            data.as_ptr(),
                            data.len() as i32,
                            buf.as_mut_ptr(),
                            buf.len() as i32,
                        )
                    };
                    if len <= 0 {
                        return Err(error());
                    }
                    String::from_utf16(&buf[..len as usize]).map_err(|_| error())?
                };
                if encode_korean(&result)? != data {
                    return Err(error());
                }
                result
            }
        };
        if text.contains('\0') {
            return Err(invalid("널 문자가 포함된 이진 파일은 편집할 수 없습니다."));
        }
        Ok((encoding, text))
    }

    pub fn encode(self, text: &str) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::with_capacity(text.len() + 3);
        match self {
            Self::Utf8 | Self::Utf8Bom => {
                if self == Self::Utf8Bom {
                    bytes.extend_from_slice(&[0xef, 0xbb, 0xbf]);
                }
                bytes.extend_from_slice(text.as_bytes());
            }
            Self::Utf16Le | Self::Utf16Be => {
                for word in std::iter::once(0xfeff).chain(text.encode_utf16()) {
                    let pair = if self == Self::Utf16Le {
                        word.to_le_bytes()
                    } else {
                        word.to_be_bytes()
                    };
                    bytes.extend_from_slice(&pair);
                }
            }
            Self::Korean => return encode_korean(text),
        }
        Ok(bytes)
    }
}
fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(windows)]
fn encode_korean(text: &str) -> io::Result<Vec<u8>> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let words: Vec<_> = text.encode_utf16().collect();
    let mut buf = vec![0; words.len() * 2];
    let mut lost = 0;
    let len = unsafe {
        WideCharToMultiByte(
            949,
            WC_NO_BEST_FIT_CHARS,
            words.as_ptr(),
            words.len() as i32,
            buf.as_mut_ptr(),
            buf.len() as i32,
            null(),
            &mut lost,
        )
    };
    if len <= 0 || lost != 0 {
        return Err(invalid(
            "CP949로 표현할 수 없는 문자가 있습니다. 상태 표시줄에서 UTF-8을 선택해 주세요.",
        ));
    }
    buf.truncate(len as usize);
    Ok(buf)
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
#[cfg_attr(target_os = "macos", derive(serde::Serialize, serde::Deserialize))]
pub enum Eol {
    #[default]
    Windows,
    Unix,
    Mac,
}

impl Eol {
    pub const ALL: [Self; 3] = [Self::Windows, Self::Unix, Self::Mac];
    pub fn name(self) -> &'static str {
        match self {
            Self::Windows => "CRLF",
            Self::Unix => "LF",
            Self::Mac => "CR",
        }
    }
    fn sequence(self) -> &'static str {
        match self {
            Self::Windows => "\r\n",
            Self::Unix => "\n",
            Self::Mac => "\r",
        }
    }
}

#[derive(Default, Debug)]
#[cfg_attr(target_os = "macos", derive(serde::Serialize, serde::Deserialize))]
pub struct Format {
    pub encoding: Encoding,
    pub eol: Eol,
    pub(crate) mixed: Vec<Eol>,
}

impl Format {
    pub fn set_eol(&mut self, eol: Eol) {
        self.eol = eol;
        self.mixed.clear();
    }
    pub fn eol_name(&self) -> &'static str {
        if self.mixed.is_empty() {
            self.eol.name()
        } else {
            "혼합"
        }
    }
    fn parse(bytes: &[u8]) -> io::Result<(Self, String)> {
        let (encoding, text) = Encoding::decode(bytes)?;
        let mut out = String::with_capacity(text.len());
        let mut endings = Vec::new();
        let mut start = 0;
        let mut counts = [0usize; 3];
        for (i, c) in text.match_indices(['\r', '\n']) {
            if i < start {
                continue;
            }
            let eol = if c == "\n" {
                Eol::Unix
            } else if text.as_bytes().get(i + 1) == Some(&b'\n') {
                Eol::Windows
            } else {
                Eol::Mac
            };
            counts[eol as usize] += 1;
            out.push_str(&text[start..i]);
            out.push('\r');
            start = i + eol.sequence().len();
            endings.push(eol);
        }
        out.push_str(&text[start..]);
        let mut eol = endings.first().copied().unwrap_or_default();
        for e in Eol::ALL {
            if counts[e as usize] > counts[eol as usize] {
                eol = e;
            }
        }
        let mixed = if counts[eol as usize] == endings.len() {
            Vec::new()
        } else {
            endings
        };
        Ok((
            Self {
                encoding,
                eol,
                mixed,
            },
            out,
        ))
    }
    pub fn serialize(&self, editor: &str) -> io::Result<Vec<u8>> {
        let mut text = String::with_capacity(editor.len());
        for (i, chunk) in editor.split('\r').enumerate() {
            if i > 0 {
                text.push_str(self.mixed.get(i - 1).unwrap_or(&self.eol).sequence());
            }
            text.push_str(chunk);
        }
        let bytes = self.encoding.encode(&text)?;
        if bytes.len() > MAX_BYTES {
            return Err(invalid("문서가 64 MiB를 초과합니다. 나눠서 저장해 주세요."));
        }
        Ok(bytes)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
#[cfg_attr(target_os = "macos", derive(serde::Serialize, serde::Deserialize))]
pub struct Stamp {
    pub(crate) modified: SystemTime,
    pub(crate) length: u64,
}
impl Stamp {
    pub(crate) fn new(meta: &Metadata) -> io::Result<Self> {
        Ok(Self {
            modified: meta.modified()?,
            length: meta.len(),
        })
    }
    pub fn of(path: &Path) -> io::Result<Option<Self>> {
        match fs::metadata(path) {
            Ok(m) => Self::new(&m).map(Some),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
}

pub fn load(path: &Path) -> io::Result<(Format, String, Stamp)> {
    let file = File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(invalid("일반 텍스트 파일을 선택해 주세요."));
    }
    if meta.len() > MAX_BYTES as u64 {
        return Err(invalid("64 MiB 이하의 문서를 열 수 있습니다."));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    let stamp = Stamp::new(&meta)?;
    if bytes.len() as u64 != stamp.length || Stamp::of(path)? != Some(stamp) {
        return Err(invalid(
            "읽는 동안 파일이 변경되었습니다. 다시 열어 주세요.",
        ));
    }
    let (format, text) = Format::parse(&bytes)?;
    Ok((format, text, stamp))
}

#[cfg(windows)]
pub fn is_markdown(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "md" | "markdown" | "mdown" | "mkd" | "mkdn"
    )
}

pub fn normalized(path: &Path) -> PathBuf {
    fs::canonicalize(path)
        .unwrap_or_else(|_| std::path::absolute(path).unwrap_or_else(|_| path.to_owned()))
}

// Write to a sibling, flush, then swap in one filesystem operation. ReplaceFileW
// preserves the target's ACL and named streams. Never truncate the open file.
pub fn store(path: &Path, bytes: &[u8], expected: Option<Stamp>) -> io::Result<()> {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let dir = path
        .parent()
        .ok_or_else(|| invalid("저장할 경로를 확인해 주세요."))?;
    let (temp, mut f) = loop {
        let name = format!(
            ".notexx-{}-{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let tmp = dir.join(name);
        if tmp == path {
            continue;
        }
        match OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(f) => break (tmp, f),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    let result = (|| {
        #[cfg(target_os = "macos")]
        if expected.is_some() {
            f.set_permissions(fs::metadata(path)?.permissions())?;
        }
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        if Stamp::of(path)? != expected {
            return Err(invalid(
                "저장 중 원본 파일이 변경되었습니다. 다시 확인해 주세요.",
            ));
        }
        #[cfg(target_os = "macos")]
        if expected.is_some() {
            fs::rename(&temp, path)?;
        } else {
            crate::macos::rename_exclusive(&temp, path)?;
        }
        #[cfg(windows)]
        {
            let target = wide_os(path.as_os_str());
            let source = wide_os(temp.as_os_str());
            let ok = unsafe {
                if expected.is_some() {
                    ReplaceFileW(target.as_ptr(), source.as_ptr(), null(), 0, null(), null())
                } else {
                    MoveFileExW(source.as_ptr(), target.as_ptr(), MOVEFILE_WRITE_THROUGH)
                }
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_formats_and_mixed_endings() {
        for enc in Encoding::ALL {
            for text in [
                "유니코드 \r\n가나다\r\n",
                "한글\n둘\n\n셋",
                "한글\r다음",
                "국어\r\n하나\n둘\r셋",
            ] {
                let bytes = enc.encode(text).unwrap();
                let (fmt, editor) = Format::parse(&bytes).unwrap();
                assert_eq!(fmt.encoding, enc);
                assert!(!editor.contains('\n'));
                assert_eq!(fmt.serialize(&editor).unwrap(), bytes);
            }
        }
    }

    #[test]
    fn reject_data_loss() {
        assert!(Encoding::Korean.encode("가💾").is_err());
        for bad in [
            b"\xFF\xFEa".as_slice(),
            b"\xFF\xFE\x00\xD8",
            b"test\x00file",
            b"\xEF\xBB\xBF\xFF",
        ] {
            assert!(Format::parse(bad).is_err());
        }
    }

    #[test]
    fn utf16_surrogates_roundtrip() {
        let text = "가💡문서\r\n둘";
        for enc in [
            Encoding::Utf16Le,
            Encoding::Utf16Be,
            Encoding::Utf8Bom,
            Encoding::Utf8,
        ] {
            let (got, s) = Encoding::decode(&enc.encode(text).unwrap()).unwrap();
            assert_eq!(s, text);
            assert_eq!(got, enc);
        }
    }

    #[test]
    fn update_is_guarded_and_leaves_no_sibling() {
        let dir = std::env::temp_dir().join(format!("notexx-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("경로 공백.md");
        store(&path, b"one", None).unwrap();
        let (_, _, stamp) = load(&path).unwrap();
        store(&path, b"second", Some(stamp)).unwrap();
        assert!(store(&path, b"stale", Some(stamp)).is_err());
        assert!(store(&path, b"new", None).is_err());
        assert_eq!(load(&path).unwrap().1, "second");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
