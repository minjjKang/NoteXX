//! A sticky has a stable automatic Pro title, independent of its first line.
//! Only replace a copy that still contains the last text written by the sticky.
use super::*;

pub const BOOK: &str = "스티커 메모";

fn copy_path(folder: &Path, stem: &str) -> io::Result<PathBuf> {
    if !automatic(stem) {
        return Err(io::Error::other("스티커 메모의 연결 정보를 확인해 주세요."));
    }
    Ok(folder.join(format!("{stem}.md")))
}

fn metadata(file: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(file) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
        Ok(meta) if ordinary(&meta) && meta.is_file() => Ok(Some(meta)),
        Ok(_) => Err(io::Error::other("스티커 메모 파일을 확인해 주세요.")),
    }
}

// Return the affected stem so an open Pro window can update just that row.
pub fn publish(
    data: &Path,
    stem: Option<&str>,
    previous: &str,
    text: &str,
    delete: bool,
) -> io::Result<Option<String>> {
    if stem.is_none() && (delete || text.trim().is_empty()) {
        return Ok(None);
    }
    if stem.is_some() && !delete && previous == text {
        return Ok(None);
    }

    let root = data.join("Notebooks");
    let folder = root.join(BOOK);
    ensure_dir(&root)?;
    if let Some(stem) = stem {
        let file = copy_path(&folder, stem)?;
        let exists = folder.try_exists()?;
        if exists {
            check_dir(&folder)?;
        }
        if exists && metadata(&file)?.is_some() {
            let (format, disk, stamp) = document::load(&file)?;
            if !delete && disk == text {
                return Ok(Some(stem.into()));
            }
            if disk == previous {
                if delete {
                    let trash = data.join("Trash");
                    ensure_dir(&trash)?;
                    let trash = trash.join(BOOK);
                    ensure_dir(&trash)?;
                    move_without_replacing(&file, unique_path(&trash, stem, ".md")?)?;
                } else {
                    document::store(&file, &format.serialize(text)?, Some(stamp))?;
                }
                return Ok(Some(stem.into()));
            }
        }
    }
    // Pro may have edited, moved or renamed the copy. Never overwrite it or
    // revive a trashed file simply because a window moved or was closed.
    if delete || text.trim().is_empty() {
        return Ok(None);
    }
    if !folder.try_exists()? && entries(&root)?.iter().all(|entry| !entry.2) {
        ensure_dir(&root.join("기본 노트북"))?;
    }
    ensure_dir(&folder)?;
    let bytes = Format::default().serialize(text)?;
    loop {
        let name = Library::draft_name();
        let file = folder.join(format!("{name}.md"));
        if !file.try_exists()? {
            document::store(&file, &bytes, None)?;
            return Ok(Some(name));
        }
    }
}

impl Library {
    // Refresh only the affected rows. Reading every notebook on each autosave
    // would also reset the current editor, undo history and live search.
    pub fn update_stickies(&mut self, stems: &[String], dirty: bool) -> io::Result<bool> {
        let root = self.root();
        check_dir(&root)?;
        let folder = root.join(BOOK);
        check_dir(&folder)?;
        let mut changes = Vec::new();
        for stem in stems {
            let path = copy_path(&folder, stem)?;
            let file = format!("{stem}.md");
            let note = if let Some(meta) = metadata(&path)? {
                let (_, body, _) = document::load(&path)?;
                Some(Note::from_file(file.clone(), modified(&meta), |_| {
                    temporary_title(&body)
                }))
            } else {
                None
            };
            changes.push((file, note));
        }
        let index = self
            .books
            .iter()
            .position(|b| b.name == BOOK)
            .unwrap_or_else(|| {
                self.books.push(Book {
                    style: BookStyle::default(),
                    name: BOOK.into(),
                    notes: Vec::new(),
                });
                self.books.len() - 1
            });
        let selected = self.note_at(self.selected).map(|n| n.file.clone());
        let mut reload = false;
        let notes = &mut self.books[index].notes;
        for (file, note) in changes {
            if self.selected.book == index && selected.as_ref() == Some(&file) {
                if dirty {
                    continue;
                }
                reload = true;
            }
            if let Some(i) = notes.iter().position(|n| n.file == file) {
                if let Some(body) = notes.remove(i).body {
                    self.cached_bytes -= body.len();
                }
            }
            if let Some(note) = note {
                notes.insert(0, note);
            }
        }
        if self.selected.book == index {
            self.selected.note =
                selected.and_then(|file| notes.iter().position(|n| n.file == file));
            if self.selected.note.is_none() && !notes.is_empty() {
                self.selected.note = Some(0);
                reload = true;
            }
        }
        self.filter("");
        Ok(reload)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notebook::tests::Scratch;

    #[test]
    fn first_lines_are_searchable_and_each_sticky_keeps_its_own_file() {
        let tmp = Scratch::new();
        let root = &tmp.0;
        assert!(publish(root, None, "", "  \r", false).unwrap().is_none());
        assert!(!root.join("Notebooks").exists());
        let text = "# 할 일 💡\r창문 닫기";
        let a = publish(root, None, "", text, false).unwrap().unwrap();
        let b = publish(root, None, "", text, false).unwrap().unwrap();
        assert_ne!(a, b);
        assert!(publish(root, Some(&a), text, text, false)
            .unwrap()
            .is_none());
        let updated = "내일\r우산 챙기기";
        assert_eq!(
            publish(root, Some(&a), text, updated, false).unwrap(),
            Some(a.clone())
        );
        let (mut lib, _) = Library::open(root).unwrap();
        assert_eq!(lib.book().name, "기본 노트북");
        let book = lib.books.iter().find(|b| b.name == BOOK).unwrap();
        assert_eq!(book.notes.len(), 2);
        lib.filter("우산");
        assert_eq!(lib.visible.len(), 1);
        let pos = lib.visible[0];
        assert_eq!(lib.note_at(pos).unwrap().title, "내일");
        assert_eq!(
            document::load(&lib.validate(pos).unwrap()).unwrap().1,
            updated
        );
        lib.filter("창문");
        assert_eq!(lib.note_at(lib.visible[0]).unwrap().title, "할 일 💡");
        publish(root, Some(&a), updated, "", true).unwrap();
        assert_eq!(entries(&root.join("Trash").join(BOOK)).unwrap().len(), 1);
        assert_eq!(entries(&lib.root().join(BOOK)).unwrap().len(), 1);
    }

    #[test]
    fn pro_edits_and_unrelated_notes_survive_sticky_changes() {
        let tmp = Scratch::new();
        let root = &tmp.0;
        let first = publish(root, None, "", "메모", false).unwrap().unwrap();
        let folder = root.join("Notebooks").join(BOOK);
        let file = folder.join(format!("{first}.md"));
        fs::write(&file, "Pro 편집").unwrap();
        assert!(publish(root, Some(&first), "메모", "", true)
            .unwrap()
            .is_none());
        let next = publish(root, Some(&first), "메모", "수정", false)
            .unwrap()
            .unwrap();
        assert_ne!(next, first);
        assert_eq!(fs::read_to_string(file).unwrap(), "Pro 편집");
        assert!(publish(root, Some("../다른 노트"), "", "변경", false).is_err());
    }

    #[test]
    fn refreshing_sticky_rows_keeps_the_selection_and_invalidates_search_results() {
        let tmp = Scratch::new();
        let (mut lib, _) = Library::open(&tmp.0).unwrap();
        let first = publish(&tmp.0, None, "", "첫째\r장보기", false)
            .unwrap()
            .unwrap();
        assert!(!lib
            .update_stickies(std::slice::from_ref(&first), false)
            .unwrap());
        let book = lib.books.iter().position(|b| b.name == BOOK).unwrap();
        assert_eq!(lib.books[book].style, BookStyle::default());
        lib.books[book].style.icon = BookIcon::Emoji("📌".into());
        lib.selected = lib.first_in(book).unwrap();
        let path = lib.current();
        lib.filter("장보기");
        assert_eq!(lib.visible.len(), 1);
        let second = publish(&tmp.0, None, "", "둘째", false).unwrap().unwrap();
        assert!(!lib.update_stickies(&[second], true).unwrap());
        assert_eq!(lib.current(), path);
        publish(&tmp.0, Some(&first), "첫째\r장보기", "수정", false).unwrap();
        assert!(lib.update_stickies(&[first], false).unwrap());
        assert_eq!(lib.book().style.icon, BookIcon::Emoji("📌".into()));
        assert_eq!(lib.current(), path);
        lib.filter("장보기");
        assert!(lib.visible.is_empty());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn refuses_linked_sticky_notebooks() {
        let tmp = Scratch::new();
        let root = tmp.0.join("Notebooks");
        fs::create_dir(&root).unwrap();
        std::os::unix::fs::symlink(&tmp.0, root.join(BOOK)).unwrap();
        assert!(publish(&tmp.0, None, "", "test", false).is_err());
    }
}
