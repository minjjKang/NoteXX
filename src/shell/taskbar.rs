//! Each editor mode owns a taskbar group even when both share the same process.
use crate::command::Mode;
use windows::{
    core::Result,
    Win32::{
        Foundation::{HWND, PROPERTYKEY},
        Storage::EnhancedStorage::{
            PKEY_AppUserModel_ID, PKEY_AppUserModel_RelaunchCommand,
            PKEY_AppUserModel_RelaunchDisplayNameResource, PKEY_AppUserModel_RelaunchIconResource,
        },
        System::{
            Com::StructuredStorage::{PropVariantChangeType, PROPVARIANT, PVCHF_DEFAULT},
            Variant::VT_LPWSTR,
        },
        UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
    },
};
use windows_sys::Win32::{
    Foundation::HWND as RawHwnd,
    UI::WindowsAndMessaging::{SendMessageW, ICON_BIG, ICON_SMALL, WM_SETICON},
};

// Keep these stable across upgrades and in sync with scripts/NoteXX.wxs.
pub(super) fn app_id(mode: Mode) -> &'static str {
    match mode {
        Mode::Light => "minjjKang.NoteXX.Light",
        Mode::Pro => "minjjKang.NoteXX.Pro",
    }
}

// Resource IDs in build.rs, not zero-based Shell indices.
pub(super) fn icon_resource(mode: Mode) -> usize {
    match mode {
        Mode::Light => 1,
        Mode::Pro => 2,
    }
}

pub(super) fn set_string(store: &IPropertyStore, key: &PROPERTYKEY, text: &str) -> Result<()> {
    // Shell properties use VT_LPWSTR, whereas From<&str> creates VT_BSTR.
    let mut value = PROPVARIANT::default();
    unsafe {
        PropVariantChangeType(
            &mut value,
            &PROPVARIANT::from(text),
            PVCHF_DEFAULT,
            VT_LPWSTR,
        )?;
        store.SetValue(key, &value)
    }
}

pub fn configure(hwnd: RawHwnd, mode: Mode) {
    for (kind, size) in [(ICON_BIG, 48), (ICON_SMALL, 16)] {
        let icon = super::app_icon(mode, size);
        unsafe { SendMessageW(hwnd, WM_SETICON, kind as usize, icon as isize) };
    }
    // A Shell failure must not prevent opening the editor.
    if let Ok(store) = unsafe { SHGetPropertyStoreForWindow::<IPropertyStore>(HWND(hwnd)) } {
        if let Ok(exe) = std::env::current_exe() {
            let (name, arg) = match mode {
                Mode::Light => ("NoteXX Light", "--light"),
                Mode::Pro => ("NoteXX Pro", "--pro"),
            };
            let command = format!("\"{}\" {arg}", exe.display());
            let icon = format!("{},-{}", exe.display(), icon_resource(mode));
            let _ = set_string(&store, &PKEY_AppUserModel_RelaunchDisplayNameResource, name);
            let _ = set_string(&store, &PKEY_AppUserModel_RelaunchIconResource, &icon);
            let _ = set_string(&store, &PKEY_AppUserModel_RelaunchCommand, &command);
        }
        // Explorer reads the relaunch properties when the ID is assigned.
        let _ = set_string(&store, &PKEY_AppUserModel_ID, app_id(mode));
    }
}

pub fn clear(hwnd: RawHwnd) {
    // Window property stores require explicit removal before the HWND goes away.
    unsafe {
        if let Ok(store) = SHGetPropertyStoreForWindow::<IPropertyStore>(HWND(hwnd)) {
            for key in [
                PKEY_AppUserModel_ID,
                PKEY_AppUserModel_RelaunchCommand,
                PKEY_AppUserModel_RelaunchIconResource,
                PKEY_AppUserModel_RelaunchDisplayNameResource,
            ] {
                let _ = store.SetValue(&key, &PROPVARIANT::default());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::tests::{test_pro, test_window};
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_GETICON;

    #[test]
    fn upgrades_keep_the_application_component_and_taskbar_ids() {
        let installer = include_str!("../../scripts/NoteXX.wxs");
        assert!(installer.contains(r#"Schedule="afterInstallExecute""#));
        assert!(installer.contains(
            r#"<Component Id="Application" Guid="7A80BEFA-050C-4882-997C-305EC3D51F5C""#
        ));
        for mode in [Mode::Light, Mode::Pro] {
            assert!(installer.contains(&format!(
                r#"Key="System.AppUserModel.ID" Value="{}""#,
                app_id(mode)
            )));
        }
    }

    #[test]
    fn embedded_icons_match_every_start_menu_resolution() {
        use windows_sys::Win32::{
            System::LibraryLoader::{
                FindResourceW, GetModuleHandleW, LoadResource, LockResource, SizeofResource,
            },
            UI::WindowsAndMessaging::{RT_GROUP_ICON, RT_ICON},
        };
        let resource = |kind, id| unsafe {
            let module = GetModuleHandleW(std::ptr::null());
            let info = FindResourceW(module, std::ptr::without_provenance(id), kind);
            assert!(!info.is_null());
            let data = LockResource(LoadResource(module, info));
            assert!(!data.is_null());
            std::slice::from_raw_parts(data.cast::<u8>(), SizeofResource(module, info) as usize)
        };
        for (mode, ico) in [
            (Mode::Light, &include_bytes!("../../assets/notexx.ico")[..]),
            (
                Mode::Pro,
                &include_bytes!("../../assets/notexx-pro.ico")[..],
            ),
        ] {
            let group = resource(RT_GROUP_ICON, icon_resource(mode));
            assert_eq!(&group[..6], &ico[..6]);
            assert_eq!(group.len(), 6 + 10 * 14);
            for (entry, source) in group[6..].chunks_exact(14).zip(ico[6..].chunks_exact(16)) {
                assert_eq!(&entry[..12], &source[..12]);
                let id = u16::from_le_bytes([entry[12], entry[13]]);
                let offset = u32::from_le_bytes(source[12..16].try_into().unwrap()) as usize;
                let len = u32::from_le_bytes(source[8..12].try_into().unwrap()) as usize;
                assert_eq!(resource(RT_ICON, id as usize), &ico[offset..offset + len]);
            }
        }
    }

    #[test]
    fn light_and_pro_windows_have_separate_taskbar_groups_and_relaunch_targets() {
        let _guard = crate::edit::test_ui();
        let light = test_window();
        let second = test_window();
        let (_data, pro) = test_pro();
        let exe = std::env::current_exe().unwrap();
        assert_ne!(app_id(Mode::Light), app_id(Mode::Pro));
        for (window, mode, name, arg, resource) in [
            (&light, Mode::Light, "NoteXX Light", "--light", 1),
            (&second, Mode::Light, "NoteXX Light", "--light", 1),
            (&pro, Mode::Pro, "NoteXX Pro", "--pro", 2),
        ] {
            let hwnd = window.hwnd();
            let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(HWND(hwnd)).unwrap() };
            let read = |key: &PROPERTYKEY| unsafe { store.GetValue(key).unwrap().to_string() };
            assert_eq!(read(&PKEY_AppUserModel_ID), app_id(mode));
            assert_eq!(read(&PKEY_AppUserModel_RelaunchDisplayNameResource), name);
            assert_eq!(
                read(&PKEY_AppUserModel_RelaunchCommand),
                format!("\"{}\" {arg}", exe.display())
            );
            assert_eq!(
                read(&PKEY_AppUserModel_RelaunchIconResource),
                format!("{},-{resource}", exe.display())
            );
            for (kind, size) in [(ICON_BIG, 48), (ICON_SMALL, 16)] {
                let icon = unsafe { SendMessageW(hwnd, WM_GETICON, kind as usize, 0) };
                assert_ne!(icon, 0);
                assert_eq!(icon, crate::shell::app_icon(mode, size) as isize);
            }
        }
    }
}
