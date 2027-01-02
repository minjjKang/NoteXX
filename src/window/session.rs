//! User-scoped recovery snapshots. Never write draft text to the source files.
use super::{Mode, Settings, View, Window};
use crate::document::{self, Encoding, Eol, Format, Stamp};
use std::{
    ffi::OsString,
    fs, io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    time::{Duration, SystemTime},
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    },
};

const MAGIC: &[u8] = b"NoteXX.drafts.1\0";
const MODES: [View; 4] = [View::Write, View::Styled, View::Split, View::Preview];

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "복원 파일의 형식이 올바르지 않습니다.",
    )
}
pub fn path() -> io::Result<PathBuf> {
    Ok(PathBuf::from(
        std::env::var_os("LOCALAPPDATA")
            .ok_or_else(|| io::Error::other("LOCALAPPDATA를 찾을 수 없습니다."))?,
    )
    .join("NoteXX")
    .join("session.dat"))
}

pub(crate) fn protect(bytes: &[u8], encrypt: bool) -> io::Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into().map_err(|_| invalid())?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut result = CRYPT_INTEGER_BLOB::default();
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut result,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut result,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if result.pbData.is_null() {
            return Err(invalid());
        }
        let data = std::slice::from_raw_parts(result.pbData, result.cbData as usize).to_vec();
        LocalFree(result.pbData.cast());
        Ok(data)
    }
}

fn put(out: &mut Vec<u8>, bytes: &[u8]) -> io::Result<()> {
    let len = u32::try_from(bytes.len()).map_err(|_| invalid())?;
    out.extend(len.to_le_bytes());
    out.extend_from_slice(bytes);
    Ok(())
}
fn epoch() -> SystemTime {
    SystemTime::UNIX_EPOCH - Duration::from_secs(11_644_473_600)
}

// Only the last active Light window participates in session.dat. Pro always
// flushes its own note, including when Quit originates from a Light window.
pub fn prepare_exit(
    path: &Path,
    windows: &mut [Window],
    last_light: Option<usize>,
) -> io::Result<bool> {
    for (idx, w) in windows.iter_mut().enumerate() {
        if Some(idx) != last_light && !w.confirm_all()? {
            return Ok(false);
        }
    }
    if let Some(i) = last_light {
        checkpoint(path, &windows[i])?;
    }
    Ok(true)
}
pub fn checkpoint(path: &Path, w: &Window) -> io::Result<()> {
    save(path,w).map_err(|e|io::Error::other(format!("탭 복원용 사본을 저장하지 못했습니다. 문서를 파일로 저장하거나 저장 공간을 확인해 주세요.\n{e}")))
}
fn save(path: &Path, w: &Window) -> io::Result<()> {
    if w.mode() != Mode::Light {
        return Ok(());
    }
    if w.empty_session() {
        return match fs::remove_file(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        };
    }
    let previous = Stamp::of(path)?;
    let mut out = MAGIC.to_vec();
    w.remember_positions();
    out.extend((w.active as u32).to_le_bytes());
    for t in &w.tabs {
        let name: Vec<u8> = t
            .path
            .as_deref()
            .unwrap_or(Path::new(""))
            .as_os_str()
            .encode_wide()
            .flat_map(u16::to_le_bytes)
            .collect();
        put(&mut out, &name)?;
        let draft = t.dirty();
        let md = t.path.as_deref().is_some_and(document::is_markdown);
        out.extend([md as u8, View::Write as u8, draft as u8]);
        let sel = t.edit.selection();
        for pos in [
            sel.start,
            sel.end,
            t.source_position.get(),
            t.read_position.get(),
        ] {
            out.extend(pos.max(0).to_le_bytes());
        }
        if !draft {
            continue;
        }
        out.push(t.stamp.is_some() as u8);
        if let Some(s) = t.stamp {
            let time = s.modified.duration_since(epoch()).map_err(|_| invalid())?;
            out.extend(time.as_secs().to_le_bytes());
            out.extend(time.subsec_nanos().to_le_bytes());
            out.extend(s.length.to_le_bytes());
        }
        out.extend([t.format.encoding as u8, t.format.eol as u8]);
        out.extend((t.format.mixed.len() as u32).to_le_bytes());
        out.extend(t.format.mixed.iter().map(|e| *e as u8));
        put(&mut out, t.edit.text()?.as_bytes())?;
    }
    let encrypted = protect(&out, true)?;
    drop(out);
    fs::create_dir_all(path.parent().ok_or_else(invalid)?)?;
    document::store(path, &encrypted, previous)
}

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        let (v, rest) = self.0.split_at_checked(n).ok_or_else(invalid)?;
        self.0 = rest;
        Ok(v)
    }
    fn number(&mut self) -> io::Result<usize> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()) as usize)
    }
    fn long(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn bytes(&mut self) -> io::Result<&'a [u8]> {
        let n = self.number()?;
        self.take(n)
    }
    fn choice<T: Copy>(&mut self, options: &[T]) -> io::Result<T> {
        options
            .get(self.take(1)?[0] as usize)
            .copied()
            .ok_or_else(invalid)
    }
    fn tab(&mut self, w: &Window, missing: &mut Vec<PathBuf>) -> io::Result<Option<super::Tab>> {
        let path = self.bytes()?;
        if path.len() % 2 != 0 || path.len() > 65536 {
            return Err(invalid());
        }
        let path = if path.is_empty() {
            None
        } else {
            let words: Vec<_> = path
                .chunks_exact(2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect();
            let p = PathBuf::from(OsString::from_wide(&words));
            if words.contains(&0) || !p.is_absolute() {
                return Err(invalid());
            }
            Some(p)
        };
        // Validate legacy presentation flags, then restore the original text in Light.
        self.choice(&[false, true])?;
        self.choice(&MODES)?;
        let draft = self.choice(&[false, true])?;
        let start = self.number()?;
        let end = self.number()?;
        let top = self.number()?;
        let read = self.number()?;
        let t = if draft {
            let stamp = if self.choice(&[false, true])? {
                let secs = self.long()?;
                let nanos = self.number()? as u32;
                if nanos >= 1_000_000_000 || path.is_none() {
                    return Err(invalid());
                }
                Some(Stamp {
                    modified: epoch()
                        .checked_add(Duration::new(secs, nanos))
                        .ok_or_else(invalid)?,
                    length: self.long()?,
                })
            } else {
                None
            };
            let encoding = self.choice(&Encoding::ALL)?;
            let eol = self.choice(&Eol::ALL)?;
            let mixed = self
                .bytes()?
                .iter()
                .map(|b| Eol::ALL.get(*b as usize).copied().ok_or_else(invalid))
                .collect::<io::Result<Vec<_>>>()?;
            let text = std::str::from_utf8(self.bytes()?).map_err(|_| invalid())?;
            if text.contains('\0') || start > end || end > text.encode_utf16().count() + 1 {
                return Err(invalid());
            }
            let mut tab = w.make_tab(
                path,
                Format {
                    encoding,
                    eol,
                    mixed,
                },
                text.to_owned(),
                stamp,
            )?;
            tab.edit.set_modified(true);
            tab.baseline = None;
            tab
        } else if let Some(p) = path {
            match document::load(&p) {
                Ok((fmt, text, stamp)) => w.make_tab(Some(p), fmt, text, Some(stamp))?,
                Err(_) => {
                    missing.push(p);
                    return Ok(None);
                }
            }
        } else {
            w.make_tab(None, Format::default(), String::new(), None)?
        };
        let len = t.edit.len() as usize;
        t.edit.select(start.min(len) as i32, end.min(len) as i32);
        t.source_position.set(top as i32);
        t.read_position.set(read as i32);
        Ok(Some(t))
    }
}

pub fn load(path: &Path, cfg: Settings) -> io::Result<(Option<Window>, Vec<PathBuf>)> {
    let encrypted = match fs::read(path) {
        Ok(data) => data,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((None, Vec::new())),
        Err(e) => return Err(e),
    };
    let data = protect(&encrypted, false)?;
    drop(encrypted);
    let mut reader = Reader(data.strip_prefix(MAGIC).ok_or_else(invalid)?);
    let active = reader.number()?;
    let mut w = Window::empty(cfg, 0, None)?;
    let mut missing = Vec::new();
    let mut selected = 0;
    let mut count = 0;
    while !reader.0.is_empty() {
        if count == active {
            selected = w.tabs.len();
        }
        if let Some(tab) = reader.tab(&w, &mut missing)? {
            w.tabs.push(tab);
        }
        count += 1;
    }
    if active >= count {
        return Err(invalid());
    }
    if w.tabs.is_empty() {
        return Ok((None, missing));
    }
    w.activate(selected.min(w.tabs.len() - 1))?;
    Ok((Some(w), missing))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::tests::{test_pro, test_window};

    #[test]
    fn old_markdown_drafts_recover_as_plain_light_tabs_with_selection() {
        let _guard = crate::edit::test_ui();
        let data = crate::notebook::tests::Scratch::new();
        let path = data.0.join("session.dat");
        let light = test_window();
        light.source().replace("# 이전 초안\r**본문**");
        light.source().select(2, 7);
        save(&path, &light).unwrap();
        let mut snapshot = protect(&fs::read(&path).unwrap(), false).unwrap();
        // A v1 untitled draft has a u32 active index and a zero-length path.
        let flags = MAGIC.len() + 8;
        for view in [View::Split, View::Styled, View::Preview] {
            snapshot[flags] = 1;
            snapshot[flags + 1] = view as u8;
            fs::write(&path, protect(&snapshot, true).unwrap()).unwrap();
            let (w, missing) = load(&path, Settings::default()).unwrap();
            let w = w.unwrap();
            assert!(missing.is_empty());
            assert_eq!(w.mode(), Mode::Light);
            assert_eq!(w.view(), View::Write);
            assert!(w.frame.preview.get().is_null());
            assert!(w.dirty());
            assert_eq!(w.source().selection(), light.source().selection());
            assert_eq!(w.source().text().unwrap(), "# 이전 초안\r**본문**");
        }
    }

    #[test]
    fn quitting_pro_alone_never_replaces_a_light_snapshot() {
        let _guard = crate::edit::test_ui();
        let (data, pro) = test_pro();
        let path = data.0.join("session.dat");
        let light = test_window();
        light.source().replace("Light 초안");
        checkpoint(&path, &light).unwrap();
        let before = fs::read(&path).unwrap();
        let note = pro.tabs[0].path.clone().unwrap();
        pro.source().replace("# Pro 본문");
        assert!(prepare_exit(&path, &mut [pro], None).unwrap());
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(fs::read_to_string(note).unwrap(), "# Pro 본문");
    }

    #[test]
    fn mixed_windows_save_the_note_and_only_the_last_light_drafts_in_either_order() {
        let _guard = crate::edit::test_ui();
        for light_index in [0, 1] {
            let (data, pro) = test_pro();
            let path = data.0.join("session.dat");
            let note = pro.tabs[0].path.clone().unwrap();
            let mut light = test_window();
            light.source().replace("첫 탭");
            light.blank().unwrap();
            light.source().replace("마지막 탭");
            pro.source().replace("# 저장할 노트");
            let mut windows = [light, pro, test_window()];
            windows.swap(0, light_index);
            assert!(prepare_exit(&path, &mut windows, Some(light_index)).unwrap());
            assert_eq!(fs::read_to_string(note).unwrap(), "# 저장할 노트");
            let (w, missing) = load(&path, Settings::default()).unwrap();
            let w = w.unwrap();
            assert!(missing.is_empty());
            assert_eq!(w.count(), 2);
            assert_eq!(w.tabs[0].edit.text().unwrap(), "첫 탭");
            assert_eq!(w.source().text().unwrap(), "마지막 탭");
        }
    }

    #[test]
    fn only_invoking_window_survives_quit_and_failed_checkpoint_keeps_tabs() {
        let _guard = crate::edit::test_ui();
        let mut windows = [test_window(), test_window(), test_window()];
        let dir = std::env::temp_dir().join(format!("NoteXX-last-window-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("session.dat");
        windows[0].blank().unwrap();
        windows[1].source().replace("마지막 창");
        windows[2].blank().unwrap();
        assert!(prepare_exit(&dir, &mut windows, Some(1)).is_err());
        assert_eq!(windows[1].source().text().unwrap(), "마지막 창");
        assert!(prepare_exit(&path, &mut windows, Some(1)).unwrap());
        drop(windows);
        let (restored, missing) = load(&path, Settings::default()).unwrap();
        let w = restored.unwrap();
        assert!(missing.is_empty());
        assert_eq!(w.count(), 1);
        assert_eq!(w.source().text().unwrap(), "마지막 창");
        assert!(w.dirty());
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn restore_clean_and_dirty_tabs_without_touching_originals() {
        let _guard = crate::edit::test_ui();
        let mut window = test_window();
        let dir = std::env::temp_dir().join(format!("NoteXX-session-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("session.dat");
        let clean = dir.join("파일 📓.txt");
        let edited = dir.join("수정.md");
        fs::write(&clean, "clean").unwrap();
        fs::write(&edited, "one\r\ntwo\nthree").unwrap();
        window.open(clean.clone()).unwrap();
        window.blank().unwrap();
        window.source().replace("# 임시 메모 📎\r\r**초안**");
        window.source().select(2, 7);
        window.open(edited.clone()).unwrap();
        window.source().replace("수정 ");
        let original = window.tabs[2].stamp;
        window.blank().unwrap();
        window.select(1).unwrap();
        save(&file, &window).unwrap();
        drop(window);
        assert_eq!(fs::read_to_string(&edited).unwrap(), "one\r\ntwo\nthree");
        let data = fs::read(&file).unwrap();
        assert!(!data
            .windows("임시 메모".len())
            .any(|x| x == "임시 메모".as_bytes()));
        fs::write(&clean, "변경된 원본").unwrap();
        let (w, missing) = load(&file, Settings::default()).unwrap();
        let mut w = w.unwrap();
        assert!(missing.is_empty());
        assert_eq!(w.count(), 4);
        assert_eq!(w.current(), 1);
        assert_eq!(w.view(), View::Write);
        assert_eq!(w.source().selected().unwrap(), "임시 메모");
        assert_eq!(w.source().text().unwrap(), "# 임시 메모 📎\r\r**초안**");
        assert!(w.tabs[1].dirty());
        assert!(!w.tabs[0].dirty() && !w.tabs[3].dirty());
        assert_eq!(w.tabs[0].edit.text().unwrap(), "변경된 원본");
        w.select(2).unwrap();
        assert_eq!(w.view(), View::Write);
        assert!(w.tabs[2].dirty());
        assert_eq!(w.tabs[2].stamp, original);
        assert_eq!(w.tabs[2].format.eol_name(), "혼합");
        assert_eq!(w.source().text().unwrap(), "수정 one\rtwo\rthree");
        assert!(w.save(false).unwrap());
        assert!(!w.tabs[2].dirty());
        assert_eq!(
            fs::read_to_string(&edited).unwrap(),
            "수정 one\r\ntwo\nthree"
        );
        assert!(!w.close_tab(3).unwrap());
        save(&file, &w).unwrap();
        drop(w);
        fs::remove_file(&clean).unwrap();
        let (restored, missing) = load(&file, Settings::default()).unwrap();
        assert_eq!(missing, [clean]);
        let restored = restored.unwrap();
        assert_eq!(restored.count(), 2);
        assert_eq!(restored.current(), 1);
        assert!(restored.tabs[0].dirty() && !restored.tabs[1].dirty());
        drop(restored);
        fs::write(&file, &data[..data.len() / 2]).unwrap();
        assert!(load(&file, Settings::default()).is_err());
        assert_eq!(fs::metadata(&file).unwrap().len(), (data.len() / 2) as u64);
        save(&file, &test_window()).unwrap();
        assert!(!file.exists());
        fs::remove_file(edited).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
