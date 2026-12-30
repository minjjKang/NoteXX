use crate::{
    dialog,
    document::{wide, wide_os},
};
use std::{
    ffi::{OsStr, OsString},
    io,
    path::Path,
    ptr::null,
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, HWND},
        System::Registry::{
            RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
            RRF_RT_REG_SZ,
        },
        UI::{
            Shell::{SHChangeNotify, ShellExecuteW, SHCNE_ASSOCCHANGED, SHCNF_IDLIST},
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
};

const CAPABILITIES: &str = r"Software\NoteXX\Capabilities";
const TYPES: &str = r"Software\NoteXX\Capabilities\FileAssociations";
pub const EXTENSIONS: [&str; 7] = [
    ".txt",
    ".log",
    ".md",
    ".markdown",
    ".mdown",
    ".mkd",
    ".mkdn",
];
pub type Selection = [bool; EXTENSIONS.len()];

fn prog_id(ext: &str) -> &'static str {
    match ext {
        ".txt" | ".log" => "NoteXX.Text",
        _ => "NoteXX.Markdown",
    }
}

pub fn registered() -> io::Result<Selection> {
    let mut selected = Selection::default();
    for (i, ext) in EXTENSIONS.iter().enumerate() {
        let mut value = [0u16; 64];
        let mut bytes = std::mem::size_of_val(&value) as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                wide(TYPES).as_ptr(),
                wide(ext).as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                value.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        match status {
            0 => selected[i] = value[..bytes as usize / 2] == wide(prog_id(ext)),
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => (),
            code => return Err(io::Error::from_raw_os_error(code as i32)),
        }
    }
    Ok(selected)
}

// Only change NoteXX's advertised formats. Leave defaults and UserChoice alone.
fn register(
    exe: &Path,
    selected: Selection,
    mut set: impl FnMut(&str, &str, Option<&OsStr>) -> io::Result<()>,
) -> io::Result<()> {
    for (ext, enabled) in EXTENSIONS.into_iter().zip(selected) {
        let id = prog_id(ext);
        set(
            &format!(r"Software\Classes\{ext}\OpenWithProgids"),
            id,
            enabled.then_some(OsStr::new("")),
        )?;
        set(TYPES, ext, enabled.then_some(OsStr::new(id)))?;
    }
    if !selected.contains(&true) {
        return set(r"Software\RegisteredApplications", "NoteXX", None);
    }
    let mut quoted = OsString::from("\"");
    quoted.push(exe);
    quoted.push("\"");
    let mut command = quoted.clone();
    command.push(r#" -- "%1""#);
    let mut icon = quoted;
    icon.push(",0");
    for (id, label) in [
        ("NoteXX.Text", "NoteXX 텍스트 문서"),
        ("NoteXX.Markdown", "NoteXX Markdown 문서"),
    ] {
        let class = format!(r"Software\Classes\{id}");
        set(&class, "", Some(label.as_ref()))?;
        set(&format!(r"{class}\DefaultIcon"), "", Some(&icon))?;
        set(&format!(r"{class}\shell\open\command"), "", Some(&command))?;
    }
    set(CAPABILITIES, "ApplicationName", Some("NoteXX".as_ref()))?;
    set(
        CAPABILITIES,
        "ApplicationDescription",
        Some("NoteXX text and Markdown editor".as_ref()),
    )?;
    set(CAPABILITIES, "ApplicationIcon", Some(&icon))?;
    set(
        r"Software\RegisteredApplications",
        "NoteXX",
        Some(CAPABILITIES.as_ref()),
    )
}

fn write_value(key: &str, name: &str, value: Option<&OsStr>) -> io::Result<()> {
    let key = wide(key);
    let name = wide(name);
    let status = if let Some(value) = value {
        let data = wide_os(value);
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            )
        }
    } else {
        let result = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
        if matches!(result, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
            return Ok(());
        }
        result
    };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

pub fn configure(owner: HWND, selected: Selection) -> io::Result<bool> {
    let exe = std::env::current_exe()?;
    let types = EXTENSIONS
        .into_iter()
        .zip(selected)
        .filter_map(|(ext, on)| on.then_some(ext))
        .collect::<Vec<_>>();
    let prompt = if types.is_empty() {
        "모든 형식에서 NoteXX 연결 프로그램 등록을 해제할까요?\n\n이미 지정한 기본 앱은 Windows 설정에서 변경하세요.".to_owned()
    } else {
        format!("다음 형식만 연결 프로그램에 등록하고 나머지는 등록을 해제합니다.\n{}\n\n{}\n\n기본 앱은 이어서 열리는 Windows 설정에서 지정하세요.", types.join(", "), exe.display())
    };
    if !dialog::confirm(owner, "파일 연결", &prompt, "적용") {
        return Ok(false);
    }
    register(&exe, selected, write_value)?;
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, null(), null());
        if types.is_empty() {
            return Ok(true);
        }
        for uri in [
            w!("ms-settings:defaultapps?registeredAppUser=NoteXX"),
            w!("ms-settings:defaultapps"),
        ] {
            if ShellExecuteW(owner, w!("open"), uri, null(), null(), SW_SHOWNORMAL) as isize > 32 {
                return Ok(true);
            }
        }
    }
    Err(io::Error::other("등록은 완료했지만 Windows 설정을 열지 못했습니다. 설정 → 앱 → 기본 앱에서 NoteXX를 검색하세요."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn applying_a_subset_removes_only_unchecked_advertisements() {
        let mut entries = BTreeMap::new();
        let exe = Path::new(r"C:\NoteXX.exe");
        for selected in [
            [true; EXTENSIONS.len()],
            [true, false, true, false, false, false, false],
            Selection::default(),
        ] {
            register(exe, selected, |key, name, value| {
                let k = (key.to_owned(), name.to_owned());
                if let Some(v) = value {
                    entries.insert(k, v.to_owned());
                } else {
                    entries.remove(&k);
                }
                Ok(())
            })
            .unwrap();
            for (ext, on) in EXTENSIONS.into_iter().zip(selected) {
                assert_eq!(entries.contains_key(&(TYPES.into(), ext.into())), on);
                assert_eq!(
                    entries.contains_key(&(
                        format!(r"Software\Classes\{ext}\OpenWithProgids"),
                        prog_id(ext).into()
                    )),
                    on
                );
            }
            assert!(entries.contains_key(&(
                r"Software\Classes\NoteXX.Text\shell\open\command".into(),
                String::new()
            )));
        }
    }

    #[test]
    fn registers_supported_types_without_replacing_defaults() {
        let mut entries = BTreeMap::new();
        register(
            Path::new(r"C:\내 앱\NoteXX.exe"),
            [true; EXTENSIONS.len()],
            |key, name, value| {
                entries.insert(
                    (key.to_owned(), name.to_owned()),
                    value.map(OsStr::to_owned),
                );
                Ok(())
            },
        )
        .unwrap();
        let get = |key: &str, name: &str| entries[&(key.to_owned(), name.to_owned())].as_deref();
        assert_eq!(
            get(r"Software\RegisteredApplications", "NoteXX"),
            Some(OsStr::new(CAPABILITIES))
        );
        for ext in [
            ".txt",
            ".log",
            ".md",
            ".markdown",
            ".mdown",
            ".mkd",
            ".mkdn",
        ] {
            let id = if crate::document::is_markdown(Path::new(&format!("note{ext}"))) {
                "NoteXX.Markdown"
            } else {
                "NoteXX.Text"
            };
            assert_eq!(
                get(&format!(r"{CAPABILITIES}\FileAssociations"), ext),
                Some(OsStr::new(id))
            );
            assert_eq!(
                get(&format!(r"Software\Classes\{ext}\OpenWithProgids"), id),
                Some(OsStr::new(""))
            );
            assert_eq!(
                get(&format!(r"Software\Classes\{id}\shell\open\command"), ""),
                Some(OsStr::new(r#""C:\내 앱\NoteXX.exe" -- "%1""#))
            );
        }
        assert_eq!(entries.len(), 24);
    }
}
