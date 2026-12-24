//! Keep Explorer navigation, multi-selection, shell extensions and overwrite
//! prompts in the native Common Item Dialog.
use crate::command::Mode;
use std::{
    ffi::OsString,
    io,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};
use windows::{
    core::{w, Result, HSTRING},
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND},
        System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER},
        UI::Shell::{Common::COMDLG_FILTERSPEC, *},
    },
};

fn local_path(item: &IShellItem) -> Result<PathBuf> {
    unsafe {
        let name = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = OsString::from_wide(name.as_wide());
        CoTaskMemFree(Some(name.0.cast()));
        Ok(path.into())
    }
}

fn choose(owner: HWND, initial: Option<&Path>, mode: Mode) -> Result<Vec<PathBuf>> {
    unsafe {
        let save = initial.is_some();
        let dialog: IFileDialog = CoCreateInstance(
            if save {
                &FileSaveDialog
            } else {
                &FileOpenDialog
            },
            None,
            CLSCTX_INPROC_SERVER,
        )?;
        let (title, label, spec) = match (initial, mode) {
            (Some(_), Mode::Pro) => (w!("노트 사본 내보내기"), w!("Markdown 노트"), w!("*.md")),
            (Some(_), Mode::Light) => (w!("다른 이름으로 저장"), w!("텍스트 문서"), w!("*.txt")),
            (None, Mode::Pro) => (
                w!("현재 노트북으로 사본 가져오기"),
                w!("Markdown 및 텍스트"),
                w!("*.md;*.markdown;*.mdown;*.mkd;*.mkdn;*.txt;*.log"),
            ),
            (None, Mode::Light) => (
                w!("파일 열기"),
                w!("텍스트 파일"),
                w!("*.txt;*.log;*.md;*.markdown;*.mdown;*.mkd;*.mkdn"),
            ),
        };
        dialog.SetTitle(title)?;
        dialog.SetFileTypes(&[
            COMDLG_FILTERSPEC {
                pszName: label,
                pszSpec: spec,
            },
            COMDLG_FILTERSPEC {
                pszName: w!("모든 파일"),
                pszSpec: w!("*.*"),
            },
        ])?;
        let flags =
            dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR | FOS_PATHMUSTEXIST;
        if let Some(path) = initial {
            dialog.SetOptions(flags | FOS_OVERWRITEPROMPT | FOS_NOREADONLYRETURN)?;
            if mode == Mode::Light
                && path
                    .extension()
                    .is_some_and(|ext| !ext.eq_ignore_ascii_case("txt"))
            {
                dialog.SetFileTypeIndex(2)?;
            } else {
                dialog.SetDefaultExtension(if mode == Mode::Pro {
                    w!("md")
                } else {
                    w!("txt")
                })?;
            }
            if let Some(parent) = path.parent().filter(|p| p.is_absolute()) {
                let folder: Result<IShellItem> =
                    SHCreateItemFromParsingName(&HSTRING::from(parent.as_os_str()), None);
                if let Ok(folder) = folder {
                    dialog.SetFolder(&folder)?;
                }
            }
            dialog.SetFileName(&HSTRING::from(path.file_name().unwrap_or_default()))?;
        } else {
            dialog.SetOptions(flags | FOS_FILEMUSTEXIST | FOS_ALLOWMULTISELECT)?;
        }
        if let Err(e) = dialog.Show(Some(owner)) {
            return if e.code() == ERROR_CANCELLED.to_hresult() {
                Ok(vec![])
            } else {
                Err(e)
            };
        }
        if save {
            return Ok(vec![local_path(&dialog.GetResult()?)?]);
        }
        let open: IFileOpenDialog = windows::core::Interface::cast(&dialog)?;
        let items = open.GetResults()?;
        (0..items.GetCount()?)
            .map(|i| local_path(&items.GetItemAt(i)?))
            .collect()
    }
}

pub fn open(hwnd: windows_sys::Win32::Foundation::HWND, mode: Mode) -> io::Result<Vec<PathBuf>> {
    choose(HWND(hwnd), None, mode).map_err(io::Error::other)
}
pub fn save_as(
    hwnd: windows_sys::Win32::Foundation::HWND,
    initial: &Path,
    mode: Mode,
) -> io::Result<Option<PathBuf>> {
    Ok(choose(HWND(hwnd), Some(initial), mode)
        .map_err(io::Error::other)?
        .into_iter()
        .next())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_multiselect() -> Result<()> {
        let data = crate::notebook::tests::Scratch::new();
        let paths = ["하나.txt", "하나 더 📔.md"].map(|n| data.0.join(n));
        for path in &paths {
            std::fs::write(path, "").unwrap();
        }
        unsafe {
            windows::Win32::System::Ole::OleInitialize(None)?;
            let result = paths
                .iter()
                .map(|path| {
                    let item: IShellItem =
                        SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None)?;
                    local_path(&item)
                })
                .collect::<Result<Vec<_>>>();
            windows::Win32::System::Ole::OleUninitialize();
            // Explorer expands the 8.3 components of the temp directory.
            let resolved = result?;
            assert_eq!(resolved.len(), paths.len());
            for (actual, expected) in resolved.iter().zip(paths) {
                assert_eq!(actual.file_name(), expected.file_name());
                assert_eq!(
                    actual.canonicalize().unwrap(),
                    expected.canonicalize().unwrap()
                );
            }
        }
        Ok(())
    }
}
