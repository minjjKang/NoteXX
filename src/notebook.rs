//! The directory tree is the catalogue. Only the last selection and view live in
//! pro.json. Names read from that file are matched against enumerated entries,
//! never used to construct a path for I/O.
use crate::{
    command::View,
    document::{self, wide_os, Format, Stamp},
};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    Storage::FileSystem::{MoveFileExW, FILE_ATTRIBUTE_REPARSE_POINT, MOVEFILE_WRITE_THROUGH},
    System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
};

#[derive(Serialize, Deserialize)]
struct Bookmark {
    selected: PathBuf,
    view: View,
}

pub struct Note {
    pub title: String,
    file: String,
    modified: u64,
}

impl Note {
    pub fn date(&self) -> String {
        let time = FILETIME {
            dwLowDateTime: self.modified as u32,
            dwHighDateTime: (self.modified >> 32) as u32,
        };
        let mut utc = SYSTEMTIME::default();
        let mut local = SYSTEMTIME::default();
        unsafe {
            if FileTimeToSystemTime(&time, &mut utc) == 0
                || SystemTimeToTzSpecificLocalTime(null(), &utc, &mut local) == 0
            {
                return String::new();
            }
        }
        format!(
            "{:04}.{:02}.{:02}   {:02}:{:02}",
            local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute
        )
    }
}

pub struct Book {
    pub name: String,
    pub notes: Vec<Note>,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Position {
    pub book: usize,
    pub note: Option<usize>,
}

pub struct Library {
    data: PathBuf,
    pub books: Vec<Book>,
    pub selected: Position,
    pub visible: Vec<Position>,
    pub filtering: bool,
}

fn checked_name(input: &str) -> io::Result<&str> {
    let name = input.trim();
    let device = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let port = device
        .strip_prefix("COM")
        .or_else(|| device.strip_prefix("LPT"));
    if name.is_empty()
        || name.ends_with('.')
        || name.encode_utf16().count() > 255
        || name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
        || input.chars().any(char::is_control)
        || matches!(
            device.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        || port.is_some_and(|s| s.chars().count() == 1 && "123456789¹²³".contains(s))
    {
        return Err(io::Error::other("Windows에서 사용할 수 있는 이름을 입력해 주세요. 경로 구분 기호나 예약된 이름은 사용할 수 없습니다."));
    }
    Ok(name)
}

fn ordinary(meta: &fs::Metadata) -> bool {
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
}

fn check_dir(path: &Path) -> io::Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || !ordinary(&m) {
        return Err(io::Error::other(
            "노트북 폴더를 확인해 주세요. 연결된 폴더는 사용할 수 없습니다.",
        ));
    }
    Ok(())
}

fn ensure_dir(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    check_dir(path)
}

fn entries(folder: &Path, directories: bool) -> io::Result<Vec<(String, u64)>> {
    check_dir(folder)?;
    let mut items = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let meta = entry.metadata()?;
        if !ordinary(&meta)
            || (if directories {
                !meta.is_dir()
            } else {
                !meta.is_file()
            })
        {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if checked_name(&name).ok() != Some(name.as_str()) {
            continue;
        }
        items.push((name, meta.last_write_time()));
    }
    Ok(items)
}

fn unique_path(folder: &Path, name: &str, suffix: &str) -> io::Result<PathBuf> {
    let mut candidate = folder.join(format!("{name}{suffix}"));
    for n in 2.. {
        if !candidate.try_exists()? {
            return Ok(candidate);
        }
        candidate = folder.join(format!("{name} ({n}){suffix}"));
    }
    unreachable!()
}

fn checked_title(name: &str) -> io::Result<&str> {
    let name = checked_name(name)?;
    if name.encode_utf16().count() > 240 {
        return Err(io::Error::other(
            "노트 제목이 너무 깁니다. 더 짧은 제목을 입력해 주세요.",
        ));
    }
    Ok(name)
}

fn move_without_replacing(source: &Path, target: PathBuf) -> io::Result<PathBuf> {
    if source == target {
        return Ok(target);
    }
    // std::fs::rename replaces an existing destination on Windows.
    let from = wide_os(source.as_os_str());
    let to = wide_os(target.as_os_str());
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(target)
}

impl Library {
    pub fn open(data: &Path) -> io::Result<(Self, View)> {
        let bookmark = fs::read(data.join("pro.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(Bookmark {
                selected: PathBuf::new(),
                view: View::Split,
            });
        Ok((Self::scan(data, &bookmark.selected)?, bookmark.view))
    }

    fn scan(data: &Path, selected: &Path) -> io::Result<Self> {
        let root = data.join("Notebooks");
        ensure_dir(&root)?;
        let mut dirs = entries(&root, true)?;
        if dirs.is_empty() {
            let default = "기본 노트북";
            fs::create_dir(root.join(default))?;
            dirs.push((default.to_owned(), 0));
        }
        dirs.sort_by_cached_key(|(name, _)| name.to_lowercase());
        let mut books = Vec::new();
        let mut active = 0;
        let mut current = 0;
        for (index, (name, _)) in dirs.into_iter().enumerate() {
            let mut notes = Vec::new();
            for (file, modified) in entries(&root.join(&name), false)? {
                let path = Path::new(&file);
                if path
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("md"))
                {
                    let title = path.file_stem().unwrap().to_string_lossy().into_owned();
                    notes.push(Note {
                        title,
                        file,
                        modified,
                    });
                }
            }
            notes.sort_by(|a, b| {
                b.modified
                    .cmp(&a.modified)
                    .then_with(|| a.title.cmp(&b.title))
            });
            if selected == Path::new(&name) || selected.parent() == Some(Path::new(&name)) {
                active = index;
                current = notes
                    .iter()
                    .position(|n| selected.file_name() == Some(n.file.as_ref()))
                    .unwrap_or(0);
            }
            books.push(Book { name, notes });
        }
        let note = (!books[active].notes.is_empty()).then_some(current);
        let mut library = Self {
            data: data.to_owned(),
            books,
            selected: Position { book: active, note },
            visible: Vec::new(),
            filtering: false,
        };
        library.filter("");
        Ok(library)
    }

    pub fn root(&self) -> PathBuf {
        self.data.join("Notebooks")
    }
    pub fn reload(&self, target: &Path) -> io::Result<Self> {
        Self::scan(
            &self.data,
            target.strip_prefix(self.root()).unwrap_or(target),
        )
    }
    pub fn remember(&self, view: View) -> io::Result<()> {
        let path = self.data.join("pro.json");
        let bookmark = Bookmark {
            selected: self.relative(self.selected),
            view,
        };
        document::store(&path, &serde_json::to_vec(&bookmark)?, Stamp::of(&path)?)
    }
    pub fn book(&self) -> &Book {
        &self.books[self.selected.book]
    }
    pub fn note_at(&self, at: Position) -> Option<&Note> {
        at.note.map(|i| &self.books[at.book].notes[i])
    }
    pub fn folder(&self) -> PathBuf {
        self.root().join(&self.book().name)
    }
    fn relative(&self, pos: Position) -> PathBuf {
        let mut path = PathBuf::from(&self.books[pos.book].name);
        if let Some(note) = self.note_at(pos) {
            path.push(&note.file);
        }
        path
    }
    pub fn current(&self) -> PathBuf {
        self.root().join(self.relative(self.selected))
    }
    pub fn first_in(&self, book: usize) -> Option<Position> {
        let b = self.books.get(book)?;
        Some(Position {
            book,
            note: (!b.notes.is_empty()).then_some(0),
        })
    }
    pub fn filter(&mut self, query: &str) {
        let key = query.trim().to_lowercase();
        self.filtering = !key.is_empty();
        self.visible.clear();
        for (book, b) in self.books.iter().enumerate() {
            if !self.filtering && book != self.selected.book {
                continue;
            }
            for (i, note) in b.notes.iter().enumerate() {
                if !self.filtering || note.title.to_lowercase().contains(&key) {
                    self.visible.push(Position {
                        book,
                        note: Some(i),
                    });
                }
            }
        }
    }

    pub fn validate(&self, pos: Position) -> io::Result<PathBuf> {
        check_dir(&self.root())?;
        check_dir(&self.root().join(&self.books[pos.book].name))?;
        let path = self.root().join(self.relative(pos));
        if pos.note.is_some() {
            let m = fs::symlink_metadata(&path)?;
            if !m.is_file() || !ordinary(&m) {
                return Err(io::Error::other("노트 파일을 확인해 주세요."));
            }
        }
        Ok(path)
    }
    pub fn update_date(&mut self) -> io::Result<()> {
        if let Some(index) = self.selected.note {
            let modified = fs::metadata(self.current())?.last_write_time();
            self.books[self.selected.book].notes[index].modified = modified;
        }
        Ok(())
    }

    pub fn create_book(&self, name: &str) -> io::Result<PathBuf> {
        check_dir(&self.root())?;
        let path = self.root().join(checked_name(name)?);
        fs::create_dir(&path)?;
        Ok(path)
    }
    pub fn suggested_book(&self) -> io::Result<String> {
        let path = unique_path(&self.root(), "새 노트북", "")?;
        Ok(path.file_name().unwrap().to_string_lossy().into_owned())
    }
    pub fn suggested_note(&self) -> io::Result<String> {
        let path = unique_path(&self.folder(), "새 노트", ".md")?;
        Ok(path.file_stem().unwrap().to_string_lossy().into_owned())
    }
    pub fn rename_book(&self, name: &str) -> io::Result<PathBuf> {
        let old = self.validate(self.selected)?;
        let folder = self.folder();
        let new = move_without_replacing(&folder, self.root().join(checked_name(name)?))?;
        Ok(new.join(old.strip_prefix(&folder).unwrap()))
    }
    pub fn remove_book(&self) -> io::Result<()> {
        if self.books.len() < 2 || !self.book().notes.is_empty() {
            return Err(io::Error::other(
                "비어 있는 노트북만 삭제할 수 있습니다. 노트북은 하나 이상 남겨 주세요.",
            ));
        }
        self.validate(self.selected)?;
        // Also refuses to remove a directory containing unrelated files.
        fs::remove_dir(self.folder())
    }
    pub fn create_note(&self, input: &str, text: &str, copy: bool) -> io::Result<PathBuf> {
        let folder = self.validate(Position {
            book: self.selected.book,
            note: None,
        })?;
        let path = if copy {
            // A Light draft's first line can be a reserved Windows name.
            let title = checked_title(input).unwrap_or("새 노트");
            unique_path(&folder, title, ".md")?
        } else {
            let title = checked_title(input)?;
            folder.join(format!("{title}.md"))
        };
        if path.try_exists()? {
            return Err(io::Error::other(
                "같은 제목의 노트가 있습니다. 다른 제목을 입력해 주세요.",
            ));
        }
        document::store(&path, &Format::default().serialize(text)?, None)?;
        Ok(path)
    }
    pub fn rename_note(&self, name: &str) -> io::Result<PathBuf> {
        self.move_note(self.selected.book, name)
    }
    pub fn move_note(&self, book: usize, title: &str) -> io::Result<PathBuf> {
        let source = self.checked_note()?;
        let target = self
            .books
            .get(book)
            .ok_or_else(|| io::Error::other("노트북을 찾을 수 없습니다."))?;
        let folder = self.root().join(&target.name);
        check_dir(&folder)?;
        move_without_replacing(
            &source,
            folder.join(format!("{}.md", checked_title(title)?)),
        )
    }
    fn checked_note(&self) -> io::Result<PathBuf> {
        if self.selected.note.is_none() {
            return Err(io::Error::other("노트를 선택해 주세요."));
        }
        self.validate(self.selected)
    }
    pub fn trash(&self) -> io::Result<PathBuf> {
        let dir = self.data.join("Trash");
        ensure_dir(&dir)?;
        Ok(dir)
    }
    pub fn trash_note(&self) -> io::Result<PathBuf> {
        let source = self.checked_note()?;
        let dir = self.trash()?.join(&self.book().name);
        ensure_dir(&dir)?;
        let title = &self.note_at(self.selected).unwrap().title;
        move_without_replacing(&source, unique_path(&dir, title, ".md")?)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    pub(crate) struct Scratch(pub PathBuf);
    impl Scratch {
        pub fn new() -> Self {
            static ID: AtomicU32 = AtomicU32::new(1);
            let path = std::env::temp_dir().join(format!(
                "NoteXX-pro-{}-{}",
                std::process::id(),
                ID.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn notebooks_are_directories_and_notes_round_trip_as_markdown() {
        let data = Scratch::new();
        let (lib, view) = Library::open(&data.0).unwrap();
        assert_eq!(view, View::Split);
        assert!(lib.visible.is_empty());
        let one = lib
            .create_note("기획 📒", "# 자료\r\r**첫째**", false)
            .unwrap();
        let two = lib.create_book("프로젝트").unwrap();
        let lib = lib.reload(&one).unwrap();
        assert_eq!(lib.books.len(), 2);
        assert_eq!(lib.visible.len(), 1);
        let target = lib.books.iter().position(|b| b.name == "프로젝트").unwrap();
        let moved = lib.move_note(target, "시안").unwrap();
        assert!(!one.exists());
        assert_eq!(moved, two.join("시안.md"));
        let lib = lib.reload(&moved).unwrap();
        let renamed = lib.rename_book("새 프로젝트").unwrap();
        assert!(!two.exists());
        let lib = lib.reload(&renamed).unwrap();
        lib.remember(View::Styled).unwrap();
        let (restored, view) = Library::open(&data.0).unwrap();
        assert_eq!(view, View::Styled);
        assert_eq!(restored.current(), renamed);
        assert_eq!(
            fs::read_to_string(&renamed).unwrap(),
            "# 자료\r\n\r\n**첫째**"
        );
        assert_eq!(restored.note_at(restored.selected).unwrap().title, "시안");
        let trash = restored.trash_note().unwrap();
        assert!(!renamed.exists());
        assert_eq!(fs::read_to_string(trash).unwrap(), "# 자료\r\n\r\n**첫째**");
        let empty = restored.reload(&renamed).unwrap();
        empty.remove_book().unwrap();
        assert!(!empty.folder().exists());
        assert!(Library::open(&data.0).unwrap().0.remove_book().is_err());
    }

    #[test]
    fn copies_and_moves_never_clobber_other_notes_and_filter_maps_back_to_book() {
        let data = Scratch::new();
        let (lib, _) = Library::open(&data.0).unwrap();
        let a = lib.create_note("회의", "A", false).unwrap();
        let b = lib.create_note("회의", "B", true).unwrap();
        assert_eq!(b.file_name().unwrap(), "회의 (2).md");
        assert!(lib.create_note("회의", "C", false).is_err());
        let other = lib.create_book("보관").unwrap();
        let second = lib.reload(&other).unwrap();
        let c = second.create_note("회의", "C", false).unwrap();
        let mut lib = second.reload(&a).unwrap();
        assert_eq!(lib.visible.len(), 2);
        assert!(lib.rename_note("회의 (2)").is_err());
        lib.filter("회의");
        assert_eq!(lib.visible.len(), 3);
        let book = lib
            .visible
            .iter()
            .find(|p| p.book != lib.selected.book)
            .unwrap()
            .book;
        assert!(lib.move_note(book, "회의").is_err());
        assert_eq!(fs::read_to_string(a).unwrap(), "A");
        assert_eq!(fs::read_to_string(b).unwrap(), "B");
        assert_eq!(fs::read_to_string(c).unwrap(), "C");
        lib.filter(" (2)");
        assert_eq!(lib.visible.len(), 1);
        assert_eq!(lib.note_at(lib.visible[0]).unwrap().title, "회의 (2)");
    }

    #[test]
    fn suggested_names_and_reserved_light_titles_never_overwrite_existing_notes() {
        let data = Scratch::new();
        let (lib, _) = Library::open(&data.0).unwrap();
        assert_eq!(lib.suggested_book().unwrap(), "새 노트북");
        lib.create_book("새 노트북").unwrap();
        assert_eq!(lib.suggested_book().unwrap(), "새 노트북 (2)");
        let first = lib.create_note("새 노트", "원문", false).unwrap();
        assert_eq!(lib.suggested_note().unwrap(), "새 노트 (2)");
        let copy = lib.create_note("CON", "사본", true).unwrap();
        assert_eq!(copy.file_name().unwrap(), "새 노트 (2).md");
        assert_eq!(fs::read_to_string(first).unwrap(), "원문");
        assert_eq!(fs::read_to_string(copy).unwrap(), "사본");
        assert_eq!(lib.suggested_note().unwrap(), "새 노트 (3)");
    }

    #[test]
    fn invalid_names_and_stale_preferences_cannot_escape_the_notebook_root() {
        let data = Scratch::new();
        let outside = data.0.join("other.md");
        fs::write(&outside, "keep").unwrap();
        fs::write(
            data.0.join("pro.json"),
            serde_json::to_vec(&Bookmark {
                selected: outside.clone(),
                view: View::Preview,
            })
            .unwrap(),
        )
        .unwrap();
        let (lib, _) = Library::open(&data.0).unwrap();
        assert_eq!(lib.selected.note, None);
        for name in [
            "",
            " ",
            ".",
            "..",
            "..\\other",
            "a/b",
            r"C:\bad",
            "끝.",
            "NUL",
            "coM1.foo",
            "LPT²",
            "a:b",
            "x\ny",
        ] {
            assert!(lib.create_book(name).is_err(), "{name}");
            assert!(lib.create_note(name, "bad", false).is_err(), "{name}");
        }
        assert_eq!(fs::read_to_string(outside).unwrap(), "keep");
        assert!(lib.folder().read_dir().unwrap().next().is_none());
        fs::write(data.0.join("pro.json"), "bad").unwrap();
        assert_eq!(Library::open(&data.0).unwrap().0.book().name, "기본 노트북");
    }
}
