//! Opt-in, per-user shell alias. No system binary, file association, system
//! environment variable, or machine-wide setting is modified.
use crate::document::{wide, wide_os};
use std::{
    io,
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{Foundation::ERROR_FILE_NOT_FOUND, System::Registry::*};

const NOTEXX: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths\notexx.exe";
const NOTEPAD: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths\notepad.exe";
const BACKUP: &str = "NoteXX.AppPaths.Backup.v1";
const LEGACY_BACKUP: &str = "Yeobaek.AppPaths.Backup.v1";
const MISSING: u32 = u32::MAX;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Value {
    kind: u32,
    bytes: Vec<u8>,
}
impl Value {
    fn path(path: &Path) -> Self {
        Self {
            kind: REG_SZ,
            bytes: wide_os(path.as_os_str())
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect(),
        }
    }

    fn matches_exe(&self, exe: &Path) -> bool {
        use windows_sys::Win32::Globalization::{CompareStringOrdinal, CSTR_EQUAL};
        if self.kind != REG_SZ || self.bytes.len() % 2 != 0 {
            return false;
        }
        let stored: Vec<u16> = self
            .bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        let actual = wide_os(exe.as_os_str());
        stored.len() == actual.len()
            && unsafe {
                CompareStringOrdinal(
                    stored.as_ptr(),
                    stored.len() as i32,
                    actual.as_ptr(),
                    actual.len() as i32,
                    1,
                ) == CSTR_EQUAL
            }
    }
    fn legacy_owner(&self) -> bool {
        self.points_to("Yeobaek.exe")
    }
    fn points_to(&self, filename: &str) -> bool {
        use std::{ffi::OsString, os::windows::ffi::OsStringExt};
        if self.kind != REG_SZ || self.bytes.len() % 2 != 0 {
            return false;
        }
        let mut name: Vec<u16> = self
            .bytes
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        if name.pop() != Some(0) || name.contains(&0) {
            return false;
        }
        let value = OsString::from_wide(&name);
        let path = Path::new(&value);
        path.is_absolute()
            && path
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case(filename))
    }
}

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}
fn check(code: u32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

impl Key {
    fn open(path: &str, edit: bool) -> io::Result<Option<Self>> {
        let access = if edit {
            KEY_QUERY_VALUE | KEY_SET_VALUE
        } else {
            KEY_QUERY_VALUE
        };
        let mut handle = null_mut();
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                wide(path).as_ptr(),
                0,
                access,
                &mut handle,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        check(status)?;
        Ok(Some(Self(handle)))
    }
    fn create(path: &str) -> io::Result<(Self, bool)> {
        let mut key = null_mut();
        let mut action = 0;
        check(unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                wide(path).as_ptr(),
                0,
                null(),
                REG_OPTION_NON_VOLATILE,
                KEY_QUERY_VALUE | KEY_SET_VALUE,
                null(),
                &mut key,
                &mut action,
            )
        })?;
        Ok((Self(key), action == REG_CREATED_NEW_KEY))
    }
    fn read(&self, name: &str) -> io::Result<Option<Value>> {
        let name = wide(name);
        let (mut kind, mut size) = (0, 0);
        let status = unsafe {
            RegQueryValueExW(
                self.0,
                name.as_ptr(),
                null(),
                &mut kind,
                null_mut(),
                &mut size,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        check(status)?;
        if size > 512 * 1024 {
            return Err(io::Error::other("연결 정보가 너무 큽니다."));
        }
        let mut bytes = vec![0; size as usize];
        check(unsafe {
            RegQueryValueExW(
                self.0,
                name.as_ptr(),
                null(),
                &mut kind,
                bytes.as_mut_ptr(),
                &mut size,
            )
        })?;
        bytes.truncate(size as usize);
        Ok(Some(Value { kind, bytes }))
    }
    fn write(&self, name: &str, value: &Value) -> io::Result<()> {
        check(unsafe {
            RegSetValueExW(
                self.0,
                wide(name).as_ptr(),
                0,
                value.kind,
                value.bytes.as_ptr(),
                value.bytes.len() as u32,
            )
        })
    }
    fn remove(&self, name: &str) -> io::Result<()> {
        let status = unsafe { RegDeleteValueW(self.0, wide(name).as_ptr()) };
        if status == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            check(status)
        }
    }
    fn remove_if_empty(&self, path: &str) -> io::Result<()> {
        let (mut keys, mut values) = (0, 0);
        check(unsafe {
            RegQueryInfoKeyW(
                self.0,
                null_mut(),
                null_mut(),
                null(),
                &mut keys,
                null_mut(),
                null_mut(),
                &mut values,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        })?;
        if keys == 0 && values == 0 {
            check(unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, wide(path).as_ptr()) })?;
        }
        Ok(())
    }
}

struct Backup {
    created: bool,
    previous: Option<Value>,
    owner: Value,
}
impl Backup {
    fn pack(&self) -> Value {
        let mut bytes = b"YB01".to_vec();
        bytes.push(self.created as u8);
        let kind = self.previous.as_ref().map_or(MISSING, |v| v.kind);
        bytes.extend_from_slice(&kind.to_le_bytes());
        bytes.extend_from_slice(&(self.owner.bytes.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&self.owner.bytes);
        if let Some(v) = &self.previous {
            bytes.extend_from_slice(&v.bytes);
        }
        Value {
            kind: REG_BINARY,
            bytes,
        }
    }
    fn unpack(v: Value) -> io::Result<Self> {
        let bad = || io::Error::other("이전 연결 정보가 손상되어 변경하지 않았습니다.");
        let data = &v.bytes;
        if v.kind != REG_BINARY || data.len() < 13 || !data.starts_with(b"YB01") || data[4] > 1 {
            return Err(bad());
        }
        let kind = u32::from_le_bytes(data[5..9].try_into().unwrap());
        let count = u32::from_le_bytes(data[9..13].try_into().unwrap()) as usize;
        if count < 4
            || count > data.len() - 13
            || count % 2 != 0
            || !matches!(kind, REG_SZ | REG_EXPAND_SZ | MISSING)
        {
            return Err(bad());
        }
        let (owner, original) = data[13..].split_at(count);
        if kind == MISSING && !original.is_empty() {
            return Err(bad());
        }
        Ok(Self {
            created: data[4] != 0,
            owner: Value {
                kind: REG_SZ,
                bytes: owner.to_vec(),
            },
            previous: (kind != MISSING).then(|| Value {
                kind,
                bytes: original.to_vec(),
            }),
        })
    }
}

fn state(path: &str, exe: &Path) -> io::Result<bool> {
    let Some(key) = Key::open(path, false)? else {
        return Ok(false);
    };
    let Some(info) = key.read(BACKUP)? else {
        return Ok(false);
    };
    let owner = Backup::unpack(info)?.owner;
    Ok(owner.matches_exe(exe) && key.read("")?.as_ref() == Some(&owner))
}

fn legacy(key: &Key, current: &Option<Value>) -> io::Result<Option<Backup>> {
    let Some(value) = key.read(LEGACY_BACKUP)? else {
        return Ok(None);
    };
    let backup = Backup::unpack(value)?;
    if !backup.owner.legacy_owner()
        || (current.as_ref() != Some(&backup.owner) && *current != backup.previous)
    {
        return Err(io::Error::other(
            "이전 버전의 연결 정보와 현재 설정이 다릅니다. 기존 연결은 변경하지 않았습니다.",
        ));
    }
    Ok(Some(backup))
}

pub fn legacy_active() -> io::Result<bool> {
    let Some(key) = Key::open(NOTEPAD, false)? else {
        return Ok(false);
    };
    let current = key.read("")?;
    Ok(legacy(&key, &current)?.is_some_and(|b| Some(b.owner) == current))
}

fn enable(path: &str, exe: &Path) -> io::Result<()> {
    let (key, created) = Key::create(path)?;
    let outcome = (|| {
        let current = key.read("")?;
        if let Some(old) = key.read(BACKUP)? {
            let mut backup = Backup::unpack(old.clone())?;
            if current.is_none() || current.as_ref() == Some(&backup.owner) {
                let owner = Value::path(exe);
                if current.as_ref() == Some(&owner) && backup.owner == owner {
                    return Ok(());
                }
                // Rebind only after opt-in, retaining the original restore target.
                backup.owner = owner;
                key.write(BACKUP, &backup.pack())?;
                let result = key.read("").and_then(|now| {
                    if now != current {
                        return Err(io::Error::other("연결이 변경되었습니다."));
                    }
                    key.write("", &backup.owner)
                });
                if result.is_err() {
                    key.write(BACKUP, &old)?;
                }
                return result;
            }
            if backup.previous != current {
                return Err(io::Error::other("다른 앱이 연결을 변경했습니다. 기존 백업을 보호하기 위해 연결을 바꾸지 않았습니다."));
            }
        }
        // Transfer the original restore target only after an explicit opt-in.
        // Keep the previous version's marker until the new owner is committed.
        let old = legacy(&key, &current)?;
        let migrate = old.is_some();
        let (created, previous) = match old {
            Some(old) => (old.created, old.previous),
            None => (created, current.clone()),
        };
        if previous
            .as_ref()
            .is_some_and(|v| !matches!(v.kind, REG_SZ | REG_EXPAND_SZ) || v.bytes.len() > 65536)
        {
            return Err(io::Error::other("기존 연결을 안전하게 백업할 수 없습니다."));
        }
        let backup = Backup {
            created,
            previous,
            owner: Value::path(exe),
        };
        key.write(BACKUP, &backup.pack())?;
        if key.read("")? != current {
            let _ = key.remove(BACKUP);
            return Err(io::Error::other(
                "연결이 변경되었습니다. 다시 시도해 주세요.",
            ));
        }
        if let Err(err) = key.write("", &backup.owner) {
            let _ = key.remove(BACKUP);
            return Err(err);
        }
        if migrate {
            key.remove(LEGACY_BACKUP)?;
        }
        Ok(())
    })();
    if outcome.is_err() && created {
        let _ = key.remove_if_empty(path);
    }
    outcome
}

fn disable(path: &str) -> io::Result<()> {
    let Some(key) = Key::open(path, true)? else {
        return Ok(());
    };
    let Some(info) = key.read(BACKUP)? else {
        return Ok(());
    };
    let backup = Backup::unpack(info)?;
    let current = key.read("")?;
    if current.as_ref() == Some(&backup.owner) {
        match backup.previous {
            Some(old) => key.write("", &old)?,
            None => key.remove("")?,
        }
    } else if current != backup.previous {
        return Err(io::Error::other(
            "다른 앱이 연결을 변경해 덮어쓰지 않았습니다.",
        ));
    }
    key.remove(BACKUP)?;
    if backup.created {
        key.remove_if_empty(path)?;
    }
    Ok(())
}

// MSI writes just the default value. Keep this key interchangeable with
// the installer, independent from the reversible notepad override.
fn own_state(path: &str, exe: &Path) -> io::Result<bool> {
    let Some(key) = Key::open(path, false)? else {
        return Ok(false);
    };
    let Some(value) = key.read("")? else {
        return Ok(false);
    };
    Ok(value.matches_exe(exe))
}
fn set_own(path: &str, exe: &Path, on: bool) -> io::Result<()> {
    let (key, created) = if on {
        Key::create(path)?
    } else if let Some(k) = Key::open(path, true)? {
        (k, false)
    } else {
        return Ok(());
    };
    let result = (|| {
        let current = key.read("")?;
        let target = Value::path(exe);
        if on {
            if current
                .as_ref()
                .is_some_and(|v| v != &target && !v.points_to("NoteXX.exe"))
            {
                return Err(io::Error::other(
                    "다른 앱이 notexx를 사용하고 있어 연결을 변경하지 않았습니다.",
                ));
            }
            if key.read("")? != current {
                return Err(io::Error::other(
                    "연결이 변경되었습니다. 다시 시도해 주세요.",
                ));
            }
            key.write("", &target)?;
        } else if current.as_ref().is_some_and(|v| v.matches_exe(exe)) {
            key.remove("")?;
            key.remove_if_empty(path)?;
        } else if current.is_some() {
            return Err(io::Error::other(
                "현재 앱의 연결이 아니므로 해제하지 않았습니다.",
            ));
        }
        Ok(())
    })();
    if result.is_err() && created {
        let _ = key.remove_if_empty(path);
    }
    result?;
    if own_state(path, exe)? != on {
        return Err(io::Error::other("notexx 연결을 확인하지 못했습니다."));
    }
    Ok(())
}
pub fn notexx_active() -> io::Result<bool> {
    own_state(NOTEXX, &std::env::current_exe()?)
}
pub fn configure_notexx(on: bool) -> io::Result<()> {
    set_own(NOTEXX, &std::env::current_exe()?, on)
}

pub fn active() -> io::Result<bool> {
    state(NOTEPAD, &std::env::current_exe()?)
}
pub fn configure(on: bool) -> io::Result<()> {
    if on {
        enable(NOTEPAD, &std::env::current_exe()?)?;
    } else {
        disable(NOTEPAD)?;
    }
    if active()? != on {
        return Err(io::Error::other(
            "notepad 연결을 확인하지 못했습니다. Win + R에서 notexx를 사용해 주세요.",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn own_name_handles_msi_portable_and_conflicts() {
        let path = format!(r"Software\NoteXX.OwnNameTest.{}", std::process::id());
        let installed = Path::new(r"C:\Programs\NoteXX\NoteXX.exe");
        let portable = Path::new(r"C:\한글 경로\NoteXX.exe");
        let (key, created) = Key::create(&path).unwrap();
        assert!(created);
        key.write("", &Value::path(installed)).unwrap();
        assert!(own_state(&path, installed).unwrap());
        assert!(own_state(&path, Path::new(r"c:\Programs\notexx\notexx.exe")).unwrap());
        set_own(&path, portable, true).unwrap();
        assert!(own_state(&path, portable).unwrap());
        assert!(set_own(&path, installed, false).is_err());
        let other = Value::path(Path::new(r"C:\Another.exe"));
        key.write("", &other).unwrap();
        assert!(set_own(&path, portable, true).is_err());
        assert_eq!(key.read("").unwrap(), Some(other));
        key.remove("").unwrap();
        drop(key);
        set_own(&path, portable, true).unwrap();
        set_own(&path, portable, false).unwrap();
        assert!(Key::open(&path, false).unwrap().is_none());
    }
    #[test]
    fn repair_missing_target_keeps_original() {
        let path = format!(r"Software\NoteXX.RepairTest.{}", std::process::id());
        let (key, created) = Key::create(&path).unwrap();
        assert!(created);
        let original = Value::path(Path::new(r"C:\Windows\notepad.exe"));
        let exe = Path::new(r"C:\한글 경로\NoteXX.exe");
        key.write("", &original).unwrap();
        enable(&path, exe).unwrap();
        key.remove("").unwrap();
        enable(&path, exe).unwrap();
        assert!(state(&path, exe).unwrap());
        disable(&path).unwrap();
        assert_eq!(key.read("").unwrap(), Some(original));
        key.remove("").unwrap();
        key.remove_if_empty(&path).unwrap();
    }

    #[test]
    fn roundtrip_only_in_scratch_key() {
        let path = format!(r"Software\NoteXX.AliasTest.{}", std::process::id());
        let exe = Path::new(r"C:\한글 경로\NoteXX.exe");
        assert!(Key::open(&path, false).unwrap().is_none());
        enable(&path, exe).unwrap();
        enable(&path, exe).unwrap();
        assert!(state(&path, exe).unwrap());
        disable(&path).unwrap();
        assert!(Key::open(&path, false).unwrap().is_none());

        let (existing, _) = Key::create(&path).unwrap();
        let mut original = Value::path(Path::new(r"%WinDir%\notepad.exe"));
        original.kind = REG_EXPAND_SZ;
        existing.write("", &original).unwrap();
        existing.write("Path", &original).unwrap();
        enable(&path, exe).unwrap();
        let other = Value::path(Path::new(r"C:\other.exe"));
        existing.write("", &other).unwrap();
        assert!(!state(&path, exe).unwrap());
        assert!(disable(&path).is_err());
        assert_eq!(existing.read("").unwrap(), Some(other));
        existing.write("", &Value::path(exe)).unwrap();
        disable(&path).unwrap();
        assert_eq!(existing.read("").unwrap().as_ref(), Some(&original));
        assert_eq!(existing.read("Path").unwrap(), Some(original));
        assert!(existing.read(BACKUP).unwrap().is_none());
        existing.remove("").unwrap();
        existing.remove("Path").unwrap();
        existing.remove_if_empty(&path).unwrap();
    }
    #[test]
    fn confirmed_upgrade_keeps_original_restore_target_in_scratch_key() {
        let path = format!(r"Software\NoteXX.UpgradeTest.{}", std::process::id());
        assert!(Key::open(&path, false).unwrap().is_none());
        let (key, _) = Key::create(&path).unwrap();
        let mut original = Value::path(Path::new(r"%WinDir%\System32\notepad.exe"));
        original.kind = REG_EXPAND_SZ;
        let old = Backup {
            created: false,
            previous: Some(original.clone()),
            owner: Value::path(Path::new(r"C:\문서 경로\yeobaek.exe")),
        };
        let new = Path::new(r"C:\앱\NoteXX.exe");
        key.write("Path", &original).unwrap();
        key.write(LEGACY_BACKUP, &old.pack()).unwrap();
        let third_party = Value::path(Path::new(r"C:\changed.exe"));
        key.write("", &third_party).unwrap();
        assert!(enable(&path, new).is_err());
        assert_eq!(key.read("").unwrap(), Some(third_party));
        assert_eq!(key.read(LEGACY_BACKUP).unwrap(), Some(old.pack()));
        key.write("", &old.owner).unwrap();
        assert!(!state(&path, new).unwrap());
        assert!(legacy(&key, &key.read("").unwrap()).unwrap().is_some());
        assert!(key.read(BACKUP).unwrap().is_none());
        enable(&path, new).unwrap();
        assert_eq!(key.read("").unwrap(), Some(Value::path(new)));
        assert!(key.read(LEGACY_BACKUP).unwrap().is_none());
        assert!(state(&path, new).unwrap());
        let moved = Path::new(r"C:\앱\새 폴더\NoteXX.exe");
        assert!(!state(&path, moved).unwrap());
        enable(&path, moved).unwrap();
        assert!(state(&path, moved).unwrap());
        disable(&path).unwrap();
        assert_eq!(key.read("").unwrap(), Some(original.clone()));
        assert_eq!(key.read("Path").unwrap(), Some(original));
        assert!(key.read(BACKUP).unwrap().is_none());
        key.remove("").unwrap();
        key.remove("Path").unwrap();
        key.remove_if_empty(&path).unwrap();
    }
    #[test]
    fn malformed_backup_never_restored() {
        let data = Backup {
            created: true,
            previous: None,
            owner: Value::path(Path::new(r"C:\some.exe")),
        }
        .pack();
        for i in 0..data.bytes.len() {
            assert!(Backup::unpack(Value {
                kind: REG_BINARY,
                bytes: data.bytes[..i].to_vec()
            })
            .is_err());
        }
    }

    #[test]
    #[ignore = "Creates and removes a unique temporary App Paths alias, never notepad.exe"]
    fn shell_resolves_disposable_alias() {
        use std::{ffi::OsString, mem::size_of, os::windows::ffi::OsStringExt, path::PathBuf};
        use windows_sys::{
            core::w,
            Win32::{
                Foundation::{CloseHandle, WAIT_OBJECT_0},
                System::{Com::*, Threading::*},
                UI::{Shell::*, WindowsAndMessaging::SW_HIDE},
            },
        };
        let alias = format!("NoteXXShellProbe{}", std::process::id());
        let key = format!(r"Software\Microsoft\Windows\CurrentVersion\App Paths\{alias}.exe");
        assert!(Key::open(&key, false).unwrap().is_none());
        let exe = std::env::current_exe().unwrap();
        let name = wide(&alias);
        enable(&key, &exe).unwrap();
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            lpFile: name.as_ptr(),
            lpParameters: w!("--list"),
            nShow: SW_HIDE,
            ..Default::default()
        };
        let init = unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) };
        let ok = unsafe { ShellExecuteExW(&mut info) };
        let err = io::Error::last_os_error();
        disable(&key).unwrap();
        if init >= 0 {
            unsafe {
                CoUninitialize();
            }
        }
        assert!(Key::open(&key, false).unwrap().is_none());
        assert!(ok != 0 && !info.hProcess.is_null(), "{err}");
        let mut buffer = vec![0u16; 32768];
        let mut len = buffer.len() as u32;
        unsafe {
            let result = QueryFullProcessImageNameW(
                info.hProcess,
                PROCESS_NAME_WIN32,
                buffer.as_mut_ptr(),
                &mut len,
            );
            let waited = WaitForSingleObject(info.hProcess, 10000);
            CloseHandle(info.hProcess);
            assert_eq!(waited, WAIT_OBJECT_0);
            assert_ne!(result, 0);
        }
        let actual = PathBuf::from(OsString::from_wide(&buffer[..len as usize]));
        assert_eq!(actual.canonicalize().unwrap(), exe.canonicalize().unwrap());
    }
}
