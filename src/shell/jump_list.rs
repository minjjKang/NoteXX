//! Use the same implicit AppUserModelID as the taskbar button and pinned EXE.
use std::path::Path;
use windows::{
    core::{Interface, Result, HSTRING},
    Win32::{
        Storage::EnhancedStorage::PKEY_Title,
        System::{
            Com::{
                CoCreateInstance,
                StructuredStorage::{PropVariantChangeType, PROPVARIANT, PVCHF_DEFAULT},
                CLSCTX_INPROC_SERVER,
            },
            Variant::VT_LPWSTR,
        },
        UI::Shell::{
            Common::{IObjectArray, IObjectCollection},
            DestinationList, EnumerableObjectCollection, ICustomDestinationList, IShellLinkW,
            PropertiesSystem::IPropertyStore,
            ShellLink, KDC_RECENT,
        },
    },
};

// Shell icon indices are zero-based, in resource ID order (see build.rs).
const TASKS: [(&str, &str, i32); 2] = [
    ("새 Light 창 열기", "--light --new-window", 0),
    ("Pro 창 열기", "--pro", 1),
];

fn tasks(exe: &Path) -> Result<IObjectArray> {
    let path = HSTRING::from(exe.as_os_str());
    unsafe {
        let items: IObjectCollection =
            CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)?;
        for (title, args, icon_index) in TASKS {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&path)?;
            link.SetArguments(&HSTRING::from(args))?;
            link.SetIconLocation(&path, icon_index)?;
            let store: IPropertyStore = link.cast()?;
            // Shell titles use VT_LPWSTR, whereas From<&str> creates VT_BSTR.
            let mut value = PROPVARIANT::default();
            PropVariantChangeType(
                &mut value,
                &PROPVARIANT::from(title),
                PVCHF_DEFAULT,
                VT_LPWSTR,
            )?;
            store.SetValue(&PKEY_Title, &value)?;
            store.Commit()?;
            items.AddObject(&link)?;
        }
        items.cast()
    }
}

pub fn register(exe: &Path) -> Result<()> {
    unsafe {
        let list: ICustomDestinationList =
            CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
        publish(&list, exe)
    }
}

fn publish(list: &ICustomDestinationList, exe: &Path) -> Result<()> {
    let items = tasks(exe)?;
    unsafe {
        let mut slots = 0;
        let _removed: IObjectArray = list.BeginList(&mut slots)?;
        // Keep Explorer's recent files when the user's privacy settings allow it.
        let _ = list.AppendKnownCategory(KDC_RECENT);
        if let Err(error) = list.AddUserTasks(&items).and_then(|_| list.CommitList()) {
            let _ = list.AbortList();
            return Err(error);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{command::Mode, shell::Launch};
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};

    #[test]
    #[ignore = "Creates and removes a temporary Windows Jump List"]
    fn explorer_accepts_the_task_list() -> Result<()> {
        let exe = std::env::current_exe().unwrap();
        let id = HSTRING::from(format!("NoteXX.Test.JumpList.{}", std::process::id()));
        unsafe {
            OleInitialize(None)?;
            let result = (|| {
                let list: ICustomDestinationList =
                    CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
                list.SetAppID(&id)?;
                let result = publish(&list, &exe);
                let cleanup = list.DeleteList(&id);
                result.and(cleanup)
            })();
            OleUninitialize();
            result
        }
    }

    #[test]
    fn shell_tasks_launch_a_new_light_window_or_the_single_pro_window() -> Result<()> {
        unsafe {
            OleInitialize(None)?;
            let result = check_links();
            OleUninitialize();
            result
        }
    }

    fn check_links() -> Result<()> {
        let exe = std::env::current_exe().unwrap();
        let items = tasks(&exe)?;
        unsafe {
            assert_eq!(items.GetCount()?, 2);
            for (i, mode) in [Mode::Light, Mode::Pro].into_iter().enumerate() {
                let link: IShellLinkW = items.GetAt(i as u32)?;
                let store: IPropertyStore = link.cast()?;
                assert_eq!(store.GetValue(&PKEY_Title)?.to_string(), TASKS[i].0);
                let mut buf = [0; 128];
                let mut icon_index = -1;
                link.GetIconLocation(&mut buf, &mut icon_index)?;
                assert_eq!(icon_index, i as i32);
                link.GetArguments(&mut buf)?;
                let args =
                    String::from_utf16(&buf[..buf.iter().position(|&v| v == 0).unwrap()]).unwrap();
                let request = Launch::arguments(args.split_whitespace().map(Into::into));
                assert_eq!(request.mode, mode);
                assert_eq!(request.wants_new_window(false), mode == Mode::Light);
                assert!(!request.tab && request.files.is_empty());
            }
        }
        Ok(())
    }
}
