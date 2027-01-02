//! AppKit owns windows and edit buffers. Each window has an independent Rust
//! document stamp and format, plus the notebook catalogue for the Pro window.
mod platform;
pub use platform::{decode_korean, encode_korean, rename_exclusive};

use crate::{
    accent,
    document::{self, Encoding, Eol, Format, Stamp},
    font::{self, Font},
    markdown::{self, Mark},
    navigation::PaneSizes,
    notebook::{self, Library, Position, View},
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    ffi::{c_char, CStr, CString},
    fs, io,
    path::{Path, PathBuf},
};

unsafe extern "C" {
    fn notexx_run();
}

pub fn run() {
    // main() invokes AppKit exactly once on the main thread.
    unsafe { notexx_run() }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
enum Request {
    FormatDate {
        parts: [u16; 6],
    },
    PublishSticky {
        path: PathBuf,
        stem: Option<String>,
        previous: String,
        delete: bool,
    },
    RefreshStickies {
        stems: Vec<String>,
        query: String,
        dirty: bool,
    },
    Snapshot,
    Restore {
        metadata: String,
    },
    Load {
        path: PathBuf,
    },
    Save {
        path: PathBuf,
        overwrite: bool,
        export: bool,
    },
    Encoding {
        index: usize,
    },
    Eol {
        index: usize,
    },
    Render {
        width: i32,
        dark: bool,
        size: u8,
        family: String,
        style: usize,
    },
    Mark {
        index: usize,
    },
    Library {
        path: PathBuf,
    },
    Remember {
        view: View,
    },
    Search {
        name: String,
    },
    Book {
        index: usize,
    },
    Note {
        index: usize,
    },
    NewBook {
        name: String,
        child: bool,
    },
    RenameBook {
        name: String,
    },
    RemoveBook,
    NewNote,
    Copy {
        name: String,
    },
    Import {
        path: PathBuf,
    },
    Title {
        name: String,
    },
    Move {
        index: usize,
    },
    Trash,
    Reload,
}

#[derive(Default)]
struct Editor {
    format: Format,
    file: Option<(PathBuf, Stamp)>,
    library: Option<Library>,
}

fn invalid() -> io::Error {
    io::Error::other("선택한 항목을 찾을 수 없습니다.")
}

fn paragraphs(text: &str) -> String {
    text.replace("\r\n", "\r").replace('\n', "\r")
}

impl Editor {
    fn format_info(&self) -> Value {
        json!({"encoding":self.format.encoding.name(),"eol":self.format.eol_name()})
    }

    fn load(&mut self, path: &Path) -> io::Result<Value> {
        let (format, text, stamp) = document::load(path)?;
        self.format = format;
        self.file = Some((path.to_owned(), stamp));
        let mut result = self.format_info();
        result["text"] = text.replace('\r', "\n").into();
        result["path"] = json!(path);
        Ok(result)
    }

    fn save(
        &mut self,
        path: PathBuf,
        text: &str,
        overwrite: bool,
        export: bool,
    ) -> io::Result<Value> {
        let previous = self
            .file
            .as_ref()
            .filter(|(p, _)| *p == path)
            .map(|(_, s)| *s);
        if let Some(lib) = &self.library {
            if !export && (previous.is_none() || lib.validate(lib.selected)? != path) {
                return Err(invalid());
            }
        }
        let current = Stamp::of(&path)?;
        if current != previous && !overwrite {
            return Ok(json!({"conflict":true}));
        }
        let text = paragraphs(text);
        document::store(&path, &self.format.serialize(&text)?, current)?;
        if !export {
            let meta = fs::metadata(&path)?;
            self.file = Some((path, Stamp::new(&meta)?));
            if let Some(lib) = &mut self.library {
                lib.update_date(Some(notebook::temporary_title(&text)), &meta);
                return Ok(json!({"catalogue":catalogue(lib)}));
            }
        }
        Ok(json!({}))
    }

    // Load before switching so a damaged file never receives the previous buffer.
    fn select(&mut self, pos: Position, reset_filter: bool) -> io::Result<Value> {
        let path = self.library.as_ref().ok_or_else(invalid)?.validate(pos)?;
        let mut result = if pos.note.is_some() {
            self.load(&path)?
        } else {
            self.file = None;
            self.format = Format::default();
            self.format_info()
        };
        let lib = self.library.as_mut().ok_or_else(invalid)?;
        lib.selected = pos;
        if reset_filter {
            lib.filter("");
        }
        result["catalogue"] = catalogue(lib);
        Ok(result)
    }

    fn switch_library(&mut self, lib: Library) -> io::Result<Value> {
        let pos = lib.selected;
        let previous = self.library.replace(lib);
        let result = self.select(pos, true);
        if result.is_err() {
            self.library = previous;
        }
        result
    }

    fn open_library(&mut self, path: &Path) -> io::Result<Value> {
        fs::create_dir_all(path)?;
        let (lib, view) = Library::open(&document::normalized(path))?;
        let mut result = self.switch_library(lib)?;
        result["view"] = json!(view);
        Ok(result)
    }

    fn request(&mut self, request: Request, text: &str) -> io::Result<Value> {
        match request {
            Request::FormatDate { parts } => crate::date_time::render(text, parts)
                .map(|text| json!({"text":text}))
                .map_err(io::Error::other),
            Request::PublishSticky {
                path,
                stem,
                previous,
                delete,
            } => {
                let stem = notebook::stickies::publish(
                    &path,
                    stem.as_deref(),
                    &paragraphs(&previous),
                    &paragraphs(text),
                    delete,
                )?;
                Ok(json!({"stem":stem}))
            }
            Request::Snapshot => {
                let metadata = serde_json::to_string(&(&self.format, &self.file))?;
                Ok(json!({"metadata":metadata}))
            }
            Request::Restore { metadata } => {
                // Keep the original stamp, even if the source has changed or disappeared.
                (self.format, self.file) = serde_json::from_str(&metadata)?;
                let mut result = self.format_info();
                result["path"] = json!(self.file.as_ref().map(|(path, _)| path));
                Ok(result)
            }
            Request::Load { path } => self.load(&document::normalized(&path)),
            Request::Save {
                path,
                overwrite,
                export,
            } => self.save(document::normalized(&path), text, overwrite, export),
            Request::Encoding { index } => {
                self.format.encoding = *Encoding::ALL.get(index).ok_or_else(invalid)?;
                Ok(self.format_info())
            }
            Request::Eol { index } => {
                self.format
                    .set_eol(*Eol::ALL.get(index).ok_or_else(invalid)?);
                Ok(self.format_info())
            }
            Request::Render {
                width,
                dark,
                size,
                family,
                style,
            } => {
                if text.encode_utf16().count() > 2_097_152 {
                    return Err(io::Error::other("미리 보기 한도를 초과했습니다."));
                }
                let font = Font {
                    face: font::family(&family).unwrap_or_default(),
                    size: size.clamp(font::MIN_SIZE, font::MAX_SIZE),
                    style: *font::Style::ALL.get(style).ok_or_else(invalid)?,
                };
                let result =
                    markdown::render_with_font(text, dark, width, font, accent::colors(dark));
                Ok(json!({"rtf":result.rtf,"tasks":result.tasks,"images":result.images}))
            }
            Request::Mark { index } => {
                let marks = [
                    Mark::Heading(1),
                    Mark::Heading(2),
                    Mark::Heading(3),
                    Mark::Bold,
                    Mark::Italic,
                    Mark::Strike,
                    Mark::Code,
                    Mark::Link,
                    Mark::Quote,
                    Mark::Bullet,
                    Mark::Number,
                    Mark::Task,
                ];
                let (value, start, end) = marks
                    .get(index)
                    .ok_or_else(invalid)?
                    .apply(&paragraphs(text));
                Ok(json!({"text":value.replace('\r',"\n"),"start":start,"end":end}))
            }
            Request::Library { path } => self.open_library(&path),
            op => self.notebook(op, text),
        }
    }

    fn notebook(&mut self, op: Request, text: &str) -> io::Result<Value> {
        let lib = self.library.as_mut().ok_or_else(invalid)?;
        let target = match op {
            Request::Remember { view } => {
                lib.remember(view, lib.navigation)?;
                return Ok(json!({}));
            }
            Request::RefreshStickies {
                stems,
                query,
                dirty,
            } => {
                let reload = lib.update_stickies(&stems, dirty)?;
                lib.search(&query, dirty.then_some(text));
                if reload {
                    let position = lib.selected;
                    return Ok(json!({"document":self.select(position, false)?}));
                }
                return Ok(json!({"catalogue":catalogue(lib)}));
            }
            Request::Search { name } => {
                lib.search(&name, Some(text));
                return Ok(catalogue(lib));
            }
            Request::Book { index } | Request::Note { index } => {
                let book = matches!(op, Request::Book { .. });
                let pos = if book {
                    lib.first_in(index)
                } else {
                    lib.visible.get(index).copied()
                }
                .ok_or_else(invalid)?;
                return self.select(pos, book);
            }
            Request::NewBook { name, child } => {
                if child {
                    lib.create_child(&name)?
                } else {
                    lib.create_book(&name)?
                }
            }
            Request::RenameBook { name } => lib.rename_book(&name)?,
            Request::RemoveBook => {
                lib.remove_book()?;
                lib.root()
            }
            Request::NewNote => lib.new_draft()?,
            Request::Copy { name } => {
                let text = paragraphs(text);
                let name = if name.is_empty() {
                    notebook::temporary_title(&text)
                } else {
                    name
                };
                lib.create_note(&name, &text, true)?
            }
            Request::Import { path } => {
                let path = document::normalized(&path);
                if path.starts_with(document::normalized(&lib.root()))
                    && path
                        .extension()
                        .is_some_and(|s| s.eq_ignore_ascii_case("md"))
                {
                    path
                } else {
                    let (_, text, _) = document::load(&path)?;
                    let title = path
                        .file_stem()
                        .and_then(|v| v.to_str())
                        .unwrap_or("새 노트");
                    lib.create_note(title, &text, true)?
                }
            }
            Request::Title { name } => {
                if lib.selected.note.is_none() {
                    return Err(invalid());
                }
                let path = lib.set_title(&name, &paragraphs(text))?;
                if let Some((old, _)) = &mut self.file {
                    *old = path;
                }
                return Ok(json!({"catalogue":catalogue(lib),"path":lib.current()}));
            }
            Request::Move { index } => {
                let title = lib.note_at(lib.selected).ok_or_else(invalid)?.stem();
                lib.move_note(index, title)?
            }
            Request::Trash => {
                lib.trash_note()?;
                lib.folder()
            }
            Request::Reload => lib.current(),
            _ => return Err(invalid()),
        };
        let next = lib.reload(&target)?;
        self.switch_library(next)
    }
}

fn catalogue(lib: &Library) -> Value {
    let books: Vec<_> = lib.books.iter().map(|b| b.display_path()).collect();
    let notes: Vec<_> = lib
        .visible
        .iter()
        .filter_map(|&p| {
            lib.note_at(p).map(|n| {
                if lib.filtering {
                    format!("{}  ·  {}", n.title, lib.books[p.book].leaf())
                } else {
                    n.title.clone()
                }
            })
        })
        .collect();
    let can_remove_book = books.len() > 1
        && lib.book().notes.is_empty()
        && !lib
            .books
            .iter()
            .any(|b| Path::new(&b.name).parent() == Some(Path::new(&lib.book().name)));
    json!({"canRemoveBook":can_remove_book,"books":books,"notes":notes,"book":lib.selected.book,
        "note":lib.visible.iter().position(|&p|p==lib.selected),
        "folder":lib.folder(),"leaf":lib.book().leaf(),
        "title":lib.note_at(lib.selected).map(|n|n.explicit_title())})
}

// Layout also runs before the library is loaded, when default sizes are enough.
#[no_mangle]
extern "C" fn nx_navigation(editor: &Editor, width: i32, height: i32) -> PaneSizes {
    editor
        .library
        .as_ref()
        .map(|lib| lib.navigation)
        .unwrap_or_default()
        .sizes(width, height)
}

#[no_mangle]
extern "C" fn nx_resize_navigation(
    editor: &mut Editor,
    width: i32,
    height: i32,
    first: bool,
    position: i32,
) {
    if let Some(lib) = &mut editor.library {
        lib.navigation.drag(width, height, first, position);
    }
}

#[no_mangle]
extern "C" fn nx_stack_lists(editor: &mut Editor, stacked: bool) {
    if let Some(lib) = &mut editor.library {
        lib.navigation.stacked = stacked;
    }
}

// Swift's Core owns the Box and frees each JSON reply after decoding it.
// The separate UTF-8 buffer avoids JSON escaping an entire document on each edit.
#[no_mangle]
extern "C" fn nx_create() -> *mut Editor {
    let mut editor = Editor::default();
    editor.format.set_eol(Eol::Unix);
    Box::into_raw(Box::new(editor))
}
#[no_mangle]
unsafe extern "C" fn nx_destroy(editor: *mut Editor) {
    drop(Box::from_raw(editor));
}
#[no_mangle]
unsafe extern "C" fn nx_release(reply: *mut c_char) {
    drop(CString::from_raw(reply));
}
#[no_mangle]
unsafe extern "C" fn nx_request(
    editor: *mut Editor,
    json: *const c_char,
    text: *const c_char,
) -> *mut c_char {
    let result = (|| -> io::Result<Value> {
        let op = serde_json::from_slice(CStr::from_ptr(json).to_bytes())?;
        let text = CStr::from_ptr(text).to_str().map_err(io::Error::other)?;
        (*editor).request(op, text)
    })()
    .unwrap_or_else(|e| json!({"error":e.to_string()}));
    CString::new(result.to_string()).unwrap().into_raw()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notebook::tests::Scratch;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn appkit_edits_preserve_format_permissions_and_detect_external_writes() {
        let data = Scratch::new();
        let path = data.0.join("한글.txt");
        let input = "문서\r\n두 줄\n셋\r";
        fs::write(&path, encode_korean(input).unwrap()).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let mut editor = Editor::default();
        let reply = editor.load(&path).unwrap();
        assert_eq!(reply["text"], "문서\n두 줄\n셋\n");
        assert_eq!(reply["eol"], "혼합");
        editor
            .save(path.clone(), "수정\n두 줄\n셋\n", false, false)
            .unwrap();
        assert_eq!(
            fs::read(&path).unwrap(),
            encode_korean("수정\r\n두 줄\n셋\r").unwrap()
        );
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        fs::write(&path, b"external").unwrap();
        let reply = editor.save(path.clone(), "수정", false, false).unwrap();
        assert_eq!(reply["conflict"], true);
        assert_eq!(fs::read(path).unwrap(), b"external");
    }

    #[test]
    fn exporting_does_not_switch_notes_or_allow_a_redirected_autosave() {
        let data = Scratch::new();
        let mut editor = Editor::default();
        editor.open_library(&data.0).unwrap();
        editor.request(Request::NewNote, "").unwrap();
        let path = editor.file.as_ref().unwrap().0.clone();
        let copy = data.0.join("사본.md");
        editor.save(copy.clone(), "사본", false, true).unwrap();
        editor.save(path.clone(), "본문", false, false).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "본문");
        fs::remove_file(&path).unwrap();
        symlink(&copy, &path).unwrap();
        assert!(editor.save(path, "덮어쓰기", true, false).is_err());
        assert_eq!(fs::read_to_string(copy).unwrap(), "사본");
    }

    #[test]
    fn failed_load_keeps_the_old_document_and_stamp() {
        let data = Scratch::new();
        let mut editor = Editor::default();
        let path = data.0.join("original.md");
        let broken = data.0.join("broken.md");
        fs::write(&path, b"ok").unwrap();
        fs::write(&broken, b"bad\0binary").unwrap();
        editor.load(&path).unwrap();
        assert!(editor.load(&broken).is_err());
        editor.save(path.clone(), "good", false, false).unwrap();
        assert_eq!(fs::read(path).unwrap(), b"good");
        assert_eq!(fs::read(broken).unwrap(), b"bad\0binary");
    }
}
