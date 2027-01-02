//! The directory tree is the catalogue. The last selection, pane widths and view live in
//! pro.json. Names read from that file are matched against enumerated entries,
//! never used to construct a path for I/O.
pub mod stickies;
#[cfg(windows)]
use crate::document::wide_os;
use crate::document::{self, Format, Stamp};
use crate::navigation::Navigation;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};
#[cfg(windows)]
use std::{os::windows::fs::MetadataExt, ptr::null};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    Storage::FileSystem::{MoveFileExW, FILE_ATTRIBUTE_REPARSE_POINT, MOVEFILE_WRITE_THROUGH},
    System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum View {
    #[default]
    Write,
    Styled,
    Split,
    Preview,
}

#[cfg(target_os = "macos")]
fn modified(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as u64)
}

#[cfg(windows)]
fn modified(meta: &fs::Metadata) -> u64 {
    meta.last_write_time()
}

#[derive(Serialize, Deserialize)]
struct Bookmark {
    selected: PathBuf,
    view: View,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    styles: BTreeMap<String, BookStyle>,
    #[serde(flatten)]
    navigation: Navigation,
}

pub struct Note {
    pub title: String,
    file: String,
    pub automatic: bool,
    body: Option<String>,
    modified: u64,
}

const DRAFT: &str = "제목 없음-";

fn automatic(stem: &str) -> bool {
    stem.strip_prefix(DRAFT)
        .is_some_and(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub fn temporary_title(text: &str) -> String {
    let line = text
        .split(['\r', '\n'])
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or("제목 없음");
    let rest = line.trim_start_matches('#');
    let title = if (1..=6).contains(&(line.len() - rest.len())) && rest.starts_with(' ') {
        rest.trim_start()
    } else {
        line
    };
    title.chars().take(80).collect()
}

impl Note {
    fn from_file(file: String, modified: u64, auto_title: impl FnOnce(&str) -> String) -> Self {
        let stem = Path::new(&file).file_stem().unwrap().to_str().unwrap();
        let automatic = automatic(stem);
        let title = if automatic {
            auto_title(&file)
        } else {
            stem.to_owned()
        };
        Self {
            title,
            file,
            automatic,
            body: None,
            modified,
        }
    }

    #[cfg(windows)]
    pub fn created(path: &Path, text: &str) -> io::Result<Self> {
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        let modified = modified(&fs::metadata(path)?);
        Ok(Self::from_file(file, modified, |_| temporary_title(text)))
    }

    pub fn explicit_title(&self) -> &str {
        if self.automatic {
            ""
        } else {
            &self.title
        }
    }
    pub fn stem(&self) -> &str {
        Path::new(&self.file).file_stem().unwrap().to_str().unwrap()
    }
    #[cfg(windows)]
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

impl Book {
    pub fn display_path(&self) -> String {
        self.name.replace(std::path::MAIN_SEPARATOR, " › ")
    }

    pub fn leaf(&self) -> &str {
        self.name.rsplit(std::path::MAIN_SEPARATOR).next().unwrap()
    }
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BookIcon {
    #[default]
    Default,
    Color(u32),
    Emoji(String),
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BookStyle {
    rank: Option<usize>,
    pub divider: bool,
    pub icon: BookIcon,
}

pub struct Book {
    pub style: BookStyle,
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
    pub navigation: Navigation,
    cached_bytes: usize,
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
    #[cfg(windows)]
    {
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
    }
    #[cfg(target_os = "macos")]
    {
        !meta.is_symlink()
    }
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

fn entries(folder: &Path) -> io::Result<Vec<(String, u64, bool)>> {
    check_dir(folder)?;
    let mut items = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let meta = entry.metadata()?;
        if !ordinary(&meta) || !(meta.is_dir() || meta.is_file()) {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if checked_name(&name).ok() != Some(name.as_str()) {
            continue;
        }
        items.push((name, modified(&meta), meta.is_dir()));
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

#[cfg(windows)]
pub fn export_name(text: &str) -> PathBuf {
    let title = temporary_title(text);
    PathBuf::from(format!(
        "{}.md",
        checked_title(&title).unwrap_or("제목 없음")
    ))
}

fn move_without_replacing(source: &Path, target: PathBuf) -> io::Result<PathBuf> {
    if source == target {
        return Ok(target);
    }
    #[cfg(target_os = "macos")]
    crate::macos::rename_exclusive(source, &target)?;
    #[cfg(windows)]
    {
        // std::fs::rename replaces an existing destination on Windows.
        let from = wide_os(source.as_os_str());
        let to = wide_os(target.as_os_str());
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
            return Err(io::Error::last_os_error());
        }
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
                styles: BTreeMap::new(),
                view: View::Split,
                navigation: Navigation::default(),
            });
        let mut lib = Self::scan(data, &bookmark.selected, bookmark.styles)?;
        lib.navigation = bookmark.navigation;
        Ok((lib, bookmark.view))
    }

    fn scan(data: &Path, selected: &Path, styles: BTreeMap<String, BookStyle>) -> io::Result<Self> {
        let root = data.join("Notebooks");
        ensure_dir(&root)?;
        let mut dirs: Vec<_> = entries(&root)?
            .into_iter()
            .filter(|e| e.2)
            .map(|e| e.0)
            .collect();
        if dirs.is_empty() {
            let default = "기본 노트북";
            fs::create_dir(root.join(default))?;
            dirs.push(default.to_owned());
        }
        // The stack pops each sibling group in display order. New folders
        // follow manually ranked siblings, in the usual alphabetical order.
        let sort = |names: &mut Vec<String>| {
            names.sort_by_cached_key(|name| {
                let rank = styles.get(name).and_then(|s| s.rank).unwrap_or(usize::MAX);
                std::cmp::Reverse((rank, name.to_lowercase()))
            });
        };
        sort(&mut dirs);
        let mut books = Vec::new();
        let mut active = 0;
        let mut current = 0;
        while let Some(name) = dirs.pop() {
            let index = books.len();
            let mut children = Vec::new();
            let mut notes = Vec::new();
            for (file, modified, dir) in entries(&root.join(&name))? {
                if dir {
                    children.push(format!("{name}{}{file}", std::path::MAIN_SEPARATOR));
                    continue;
                }
                let path = Path::new(&file);
                if path
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("md"))
                {
                    notes.push(Note::from_file(file, modified, |file| {
                        document::load(&root.join(&name).join(file))
                            .map(|(_, text, _)| temporary_title(&text))
                            .unwrap_or_else(|_| "제목 없음".into())
                    }));
                }
            }
            sort(&mut children);
            dirs.extend(children);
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
            let style = styles.get(&name).cloned().unwrap_or_default();
            books.push(Book { name, notes, style });
        }
        let note = (!books[active].notes.is_empty()).then_some(current);
        let mut library = Self {
            data: data.to_owned(),
            books,
            selected: Position { book: active, note },
            visible: Vec::new(),
            filtering: false,
            navigation: Navigation::default(),
            cached_bytes: 0,
        };
        library.filter("");
        Ok(library)
    }

    fn styles(&self) -> BTreeMap<String, BookStyle> {
        self.books
            .iter()
            .filter(|b| b.style != BookStyle::default())
            .map(|b| (b.name.clone(), b.style.clone()))
            .collect()
    }

    #[cfg(windows)]
    pub fn move_book(&mut self, down: bool) -> bool {
        let from = self.selected.book;
        let parent = Path::new(&self.book().name).parent();
        let siblings: Vec<_> = self
            .books
            .iter()
            .enumerate()
            .filter_map(|(i, b)| (Path::new(&b.name).parent() == parent).then_some(i))
            .collect();
        let Some(pair) = siblings.windows(2).find(|pair| {
            if down {
                pair[0] == from
            } else {
                pair[1] == from
            }
        }) else {
            return false;
        };
        let (start, middle) = (pair[0], pair[1]);
        let end = middle
            + self.books[middle..]
                .iter()
                .take_while(|b| Path::new(&b.name).starts_with(&self.books[middle].name))
                .count();

        // Swap whole subtrees and translate every live note index with them.
        self.books[start..end].rotate_left(middle - start);
        let translate = |i| {
            if (start..middle).contains(&i) {
                i + (end - middle)
            } else if (middle..end).contains(&i) {
                i - (middle - start)
            } else {
                i
            }
        };
        self.selected.book = translate(from);
        for pos in &mut self.visible {
            pos.book = translate(pos.book);
        }
        self.visible.sort_by_key(|pos| pos.book);
        for i in siblings {
            let new = translate(i);
            self.books[new].style.rank = Some(new);
        }
        true
    }

    pub fn root(&self) -> PathBuf {
        self.data.join("Notebooks")
    }
    pub fn reload(&self, target: &Path) -> io::Result<Self> {
        let mut lib = Self::scan(
            &self.data,
            target.strip_prefix(self.root()).unwrap_or(target),
            self.styles(),
        )?;
        lib.navigation = self.navigation;
        Ok(lib)
    }
    pub fn remember(&self, view: View, navigation: Navigation) -> io::Result<()> {
        let path = self.data.join("pro.json");
        let bookmark = Bookmark {
            selected: self.relative(self.selected),
            styles: self.styles(),
            navigation,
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
        self.search(query, None);
    }

    pub fn search(&mut self, query: &str, draft: Option<&str>) {
        let key = query.trim().to_lowercase();
        self.filtering = !key.is_empty();
        self.visible.clear();
        for book in 0..self.books.len() {
            if !self.filtering && book != self.selected.book {
                continue;
            }
            for i in 0..self.books[book].notes.len() {
                let pos = Position {
                    book,
                    note: Some(i),
                };
                let n = &self.books[book].notes[i];
                let current = draft.filter(|_| pos == self.selected);
                let found = if !self.filtering
                    || (!n.automatic || current.is_none()) && n.title.to_lowercase().contains(&key)
                {
                    true
                } else if let Some(text) = current {
                    text.to_lowercase().contains(&key)
                } else if let Some(body) = &n.body {
                    body.contains(&key)
                } else if let Ok((_, text, _)) = self.validate(pos).and_then(|p| document::load(&p))
                {
                    let body = text.to_lowercase();
                    let hit = body.contains(&key);
                    if self.cached_bytes + body.len() <= 16 * 1024 * 1024 {
                        self.cached_bytes += body.len();
                        self.books[book].notes[i].body = Some(body);
                    }
                    hit
                } else {
                    false
                };
                if found {
                    self.visible.push(pos);
                }
            }
        }
    }

    pub fn validate(&self, pos: Position) -> io::Result<PathBuf> {
        check_dir(&self.root())?;
        let mut folder = self.root();
        for part in Path::new(&self.books[pos.book].name).components() {
            folder.push(part);
            check_dir(&folder)?;
        }
        let path = self.root().join(self.relative(pos));
        if pos.note.is_some() {
            let m = fs::symlink_metadata(&path)?;
            if !m.is_file() || !ordinary(&m) {
                return Err(io::Error::other("노트 파일을 확인해 주세요."));
            }
        }
        Ok(path)
    }
    pub fn update_date(&mut self, title: Option<String>, metadata: &fs::Metadata) {
        if let Some(index) = self.selected.note {
            let n = &mut self.books[self.selected.book].notes[index];
            if n.automatic {
                if let Some(title) = title {
                    n.title = title;
                }
            }
            n.modified = modified(metadata);
            if let Some(body) = n.body.take() {
                self.cached_bytes -= body.len();
            }
        }
    }

    pub fn create_book(&self, name: &str) -> io::Result<PathBuf> {
        check_dir(&self.root())?;
        let path = self.root().join(checked_name(name)?);
        fs::create_dir(&path)?;
        Ok(path)
    }
    #[cfg(any(windows, test))]
    pub fn suggested_book(&self) -> io::Result<String> {
        let path = unique_path(&self.root(), "새 노트북", "")?;
        Ok(path.file_name().unwrap().to_string_lossy().into_owned())
    }
    pub fn create_child(&self, name: &str) -> io::Result<PathBuf> {
        let folder = self.validate(Position {
            book: self.selected.book,
            note: None,
        })?;
        let path = folder.join(checked_name(name)?);
        fs::create_dir(&path)?;
        Ok(path)
    }
    #[cfg(windows)]
    pub fn suggested_child(&self) -> io::Result<String> {
        let path = unique_path(&self.folder(), "새 노트북", "")?;
        Ok(path.file_name().unwrap().to_string_lossy().into_owned())
    }
    pub fn new_draft(&self) -> io::Result<PathBuf> {
        self.create_note(&Self::draft_name(), "", false)
    }
    // Only switch after the editor for the new file has been created successfully.
    #[cfg(windows)]
    pub fn select_created(&mut self, book: usize, note: Note) {
        let notes = &mut self.books[book].notes;
        // An externally deleted note may still be listed under the same name.
        if let Some(i) = notes.iter().position(|old| old.file == note.file) {
            if let Some(body) = notes.remove(i).body {
                self.cached_bytes -= body.len();
            }
        }
        notes.insert(0, note);
        self.selected = Position {
            book,
            note: Some(0),
        };
        self.filter("");
    }

    fn draft_name() -> String {
        let ticks = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as u64;
        format!("{DRAFT}{ticks:016x}")
    }
    pub fn rename_book(&mut self, name: &str) -> io::Result<PathBuf> {
        let old = self.validate(self.selected)?;
        let folder = self.folder();
        let new = move_without_replacing(&folder, folder.with_file_name(checked_name(name)?))?;
        let root = self.root();
        let before = folder.strip_prefix(&root).unwrap();
        let after = new.strip_prefix(&root).unwrap();
        for book in &mut self.books[self.selected.book..] {
            let Ok(rest) = Path::new(&book.name).strip_prefix(before) else {
                break;
            };
            let mut path = after.to_owned();
            if !rest.as_os_str().is_empty() {
                path.push(rest);
            }
            book.name = path.to_string_lossy().into_owned();
        }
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
        self.create_note_in(self.selected.book, input, text, copy)
    }
    pub fn create_note_in(
        &self,
        book: usize,
        input: &str,
        text: &str,
        copy: bool,
    ) -> io::Result<PathBuf> {
        let folder = self.check_book(book)?;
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
    pub fn set_title(&mut self, name: &str, text: &str) -> io::Result<PathBuf> {
        let empty = name.trim().is_empty();
        if automatic(name.trim()) {
            return Err(io::Error::other(
                "자동 생성 파일 이름은 사용할 수 없습니다.",
            ));
        }
        let path = self.rename_note(&if empty {
            Self::draft_name()
        } else {
            name.trim().to_owned()
        })?;
        let note = &mut self.books[self.selected.book].notes[self.selected.note.unwrap()];
        note.file = path.file_name().unwrap().to_string_lossy().into_owned();
        note.automatic = empty;
        note.title = if empty {
            temporary_title(text)
        } else {
            name.trim().to_owned()
        };
        Ok(path)
    }
    pub fn rename_note(&self, name: &str) -> io::Result<PathBuf> {
        self.move_note(self.selected.book, name)
    }
    pub fn move_note(&self, book: usize, title: &str) -> io::Result<PathBuf> {
        let source = self.checked_note()?;
        let folder = self.check_book(book)?;
        move_without_replacing(
            &source,
            folder.join(format!("{}.md", checked_title(title)?)),
        )
    }
    fn check_book(&self, book: usize) -> io::Result<PathBuf> {
        self.books
            .get(book)
            .ok_or_else(|| io::Error::other("노트북을 찾을 수 없습니다."))?;
        self.validate(Position { book, note: None })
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
        let mut dir = self.trash()?;
        for part in Path::new(&self.book().name).components() {
            dir.push(part);
            ensure_dir(&dir)?;
        }
        let title = self.note_at(self.selected).unwrap().stem();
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
        let mut lib = lib.reload(&moved).unwrap();
        let renamed = lib.rename_book("새 프로젝트").unwrap();
        assert!(!two.exists());
        let lib = lib.reload(&renamed).unwrap();
        lib.remember(View::Styled, lib.navigation).unwrap();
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
    fn old_column_widths_survive_stacked_navigation_and_reload() {
        let data = Scratch::new();
        fs::write(
            data.0.join("pro.json"),
            br#"{"selected":"","view":"Preview","widths":[200,270]}"#,
        )
        .unwrap();
        let (mut lib, view) = Library::open(&data.0).unwrap();
        assert_eq!(view, View::Preview);
        assert_eq!(lib.navigation.widths, [200, 270]);
        assert!(!lib.navigation.stacked);
        lib.navigation.stacked = true;
        lib.navigation.drag(1100, 600, false, 320);
        lib.navigation.drag(1100, 600, true, 240);
        lib.remember(view, lib.navigation).unwrap();
        let restored = Library::open(&data.0).unwrap().0;
        assert_eq!(
            restored.reload(&restored.current()).unwrap().navigation,
            lib.navigation
        );
    }

    #[test]
    fn nested_books_preserve_paths_selection_and_search_across_renames() {
        let data = Scratch::new();
        let (lib, _) = Library::open(&data.0).unwrap();
        let root = lib.folder();
        let child = lib.create_child("하위").unwrap();
        assert!(lib.create_child("../밖").is_err());
        let lib = lib.reload(&child).unwrap();
        let sub = lib.create_child("자료").unwrap();
        let lib = lib.reload(&sub).unwrap();
        let path = lib.create_note("요약", "한글 KEYword 검색", false).unwrap();
        fs::write(sub.join("손상.md"), b"bad\0file\0").unwrap();
        let mut lib = lib.reload(&root).unwrap();
        assert!(lib.remove_book().is_err());
        lib.filter("keyword");
        assert_eq!(lib.visible.len(), 1);
        lib.selected = lib.visible[0];
        assert_eq!(lib.current(), path);
        let renamed = lib.rename_book("참고").unwrap();
        assert_eq!(renamed, child.join("참고").join("요약.md"));
        let lib = lib.reload(&renamed).unwrap();
        lib.remember(
            View::Write,
            Navigation {
                widths: [210, 260],
                ..Default::default()
            },
        )
        .unwrap();
        let (lib, _) = Library::open(&data.0).unwrap();
        assert_eq!(lib.current(), renamed);
        assert_eq!(lib.navigation.widths, [210, 260]);
        assert_eq!(lib.book().leaf(), "참고");
        assert!(lib
            .trash_note()
            .unwrap()
            .ends_with("기본 노트북/하위/참고/요약.md"));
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
        let copy = lib.create_note("CON", "사본", true).unwrap();
        assert_eq!(copy.file_name().unwrap(), "새 노트 (2).md");
        assert_eq!(fs::read_to_string(first).unwrap(), "원문");
        assert_eq!(fs::read_to_string(copy).unwrap(), "사본");
    }

    #[cfg(windows)]
    #[test]
    fn manual_order_keeps_subtrees_search_and_styles_across_renames() {
        let data = Scratch::new();
        let root = data.0.join("Notebooks");
        for name in ["A", "A/x", "A/y", "B", "B/z"] {
            let path = root.join(name);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("hit.md"), name).unwrap();
        }
        let (mut lib, view) = Library::open(&data.0).unwrap();
        let current = lib.current();
        lib.filter("hit");
        assert!(!lib.move_book(false));
        assert!(lib.move_book(true));
        assert!(!lib.move_book(true));
        assert_eq!(lib.current(), current);
        assert_eq!(
            lib.visible
                .iter()
                .map(|p| lib.books[p.book].leaf())
                .collect::<Vec<_>>(),
            ["B", "z", "A", "x", "y"]
        );
        assert_eq!(lib.visible[2], lib.selected);
        lib.books[2].style.divider = true;
        lib.books[4].style.icon = BookIcon::Emoji("👩‍💻".into());
        lib.selected = lib.visible[4];
        assert!(lib.move_book(false));
        assert!(!lib.move_book(false));
        assert_eq!(lib.current(), root.join("A/y/hit.md"));
        lib.selected = lib.visible[2];
        let renamed = lib.rename_book("AA").unwrap();
        lib.create_book("0").unwrap();
        let lib = lib.reload(&renamed).unwrap();
        lib.remember(view, lib.navigation).unwrap();
        let (lib, _) = Library::open(&data.0).unwrap();
        assert_eq!(lib.current(), renamed);
        assert_eq!(
            lib.books.iter().map(Book::leaf).collect::<Vec<_>>(),
            ["B", "z", "AA", "y", "x", "0"]
        );
        assert!(lib.book().style.divider);
        assert_eq!(lib.books[3].style.icon, BookIcon::Emoji("👩‍💻".into()));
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
                styles: BTreeMap::new(),
                view: View::Preview,
                navigation: Navigation::default(),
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
