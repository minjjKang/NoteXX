use std::{
    io,
    os::windows::process::CommandExt,
    process::Command,
    sync::mpsc::{self, Receiver},
};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{PostMessageW, WM_APP},
};

fn shell(script: &str) -> Command {
    let mut cmd = Command::new(
        std::path::PathBuf::from(
            std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()),
        )
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
    );
    cmd.env_remove("PSModulePath")
        .creation_flags(0x08000000)
        .args(["-NoProfile", "-NonInteractive", "-Command", script]);
    cmd
}
pub struct Check {
    pub manual: bool,
    rx: Receiver<String>,
}
impl Check {
    pub fn start(hwnd: HWND, manual: bool) -> io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let target = hwnd as usize;
        std::thread::Builder::new().spawn(move || {
            let result = shell(include_str!("../scripts/check-update.ps1"))
                .env("NOTEXX_VERSION", env!("CARGO_PKG_VERSION"))
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
                .unwrap_or_default();
            if tx.send(result).is_ok() {
                unsafe {
                    PostMessageW(target as HWND, WM_APP + 33, 0, 0);
                }
            }
        })?;
        Ok(Self { manual, rx })
    }
    pub fn result(self) -> String {
        self.rx.try_recv().unwrap_or_default()
    }
}
pub fn install(version: &str, hash: &str, silent: bool) -> io::Result<()> {
    // Run the installer outside the package so the updater itself does not
    // keep the old package in use. All arguments are passed via the environment.
    let mut cmd = shell(include_str!("../scripts/install-update.ps1"));
    cmd.env("NOTEXX_VERSION", version)
        .env("NOTEXX_HASH", hash)
        .env(
            "NOTEXX_FAMILY",
            crate::alias::package_family().unwrap_or_default(),
        )
        .env("NOTEXX_RESTART_HIDDEN", if silent { "1" } else { "0" })
        .env("NOTEXX_PID", std::process::id().to_string());
    start_helper(&cmd)
}

fn start_helper(cmd: &Command) -> io::Result<()> {
    use crate::document::{wide, wide_os};
    use std::{
        mem::size_of,
        os::windows::ffi::OsStrExt,
        ptr::{null, null_mut},
    };
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::{
            Threading::*,
            WindowsProgramming::PROCESS_CREATION_DESKTOP_APP_BREAKAWAY_ENABLE_PROCESS_TREE,
        },
    };
    let exe = wide_os(cmd.get_program());
    let mut line = String::from("powershell.exe");
    for arg in cmd.get_args() {
        let arg = arg.to_string_lossy();
        if arg.contains('"') {
            return Err(io::Error::other("Unexpected quote in updater script"));
        }
        line.push_str(&format!(" \"{arg}\""));
    }
    let mut line = wide(&line);
    let mut env: Vec<_> = std::env::vars_os()
        .filter(|(k, _)| !cmd.get_envs().any(|(key, _)| key.eq_ignore_ascii_case(k)))
        .collect();
    env.extend(
        cmd.get_envs()
            .filter_map(|(k, v)| Some((k.to_owned(), v?.to_owned()))),
    );
    env.sort_by_cached_key(|(k, _)| k.to_string_lossy().to_uppercase());
    let mut block = Vec::new();
    for (k, v) in env {
        block.extend(k.encode_wide());
        block.push(61);
        block.extend(wide_os(&v));
    }
    block.push(0);
    let mut si = STARTUPINFOEXW::default();
    si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    let mut pi = PROCESS_INFORMATION::default();
    let policy = PROCESS_CREATION_DESKTOP_APP_BREAKAWAY_ENABLE_PROCESS_TREE;
    unsafe {
        let mut bytes = 0;
        InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut bytes);
        if bytes == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        si.lpAttributeList = storage.as_mut_ptr().cast();
        if InitializeProcThreadAttributeList(si.lpAttributeList, 1, 0, &mut bytes) == 0 {
            return Err(io::Error::last_os_error());
        }
        let ok = UpdateProcThreadAttribute(
            si.lpAttributeList,
            0,
            PROC_THREAD_ATTRIBUTE_DESKTOP_APP_POLICY as usize,
            (&policy as *const u32).cast(),
            size_of::<u32>(),
            null_mut(),
            null(),
        ) != 0
            && CreateProcessW(
                exe.as_ptr(),
                line.as_mut_ptr(),
                null(),
                null(),
                0,
                CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                block.as_ptr().cast(),
                null(),
                &si.StartupInfo,
                &mut pi,
            ) != 0;
        let err = io::Error::last_os_error();
        DeleteProcThreadAttributeList(si.lpAttributeList);
        if !ok {
            return Err(err);
        }
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn updater_process_receives_environment_and_script() {
        let marker =
            std::env::temp_dir().join(format!("NoteXX-helper-{}-테스트.txt", std::process::id()));
        assert!(!marker.exists());
        let script = include_str!("../scripts/install-update.ps1");
        assert!(!script.contains('"'));
        let mut cmd=shell("$ErrorActionPreference='Stop'\n[IO.File]::WriteAllText($env:NOTEXX_TEST_PATH,$env:NOTEXX_TEST_DATA)");
        cmd.env("NOTEXX_TEST_PATH", &marker)
            .env("NOTEXX_TEST_DATA", "한글 테스트");
        start_helper(&cmd).unwrap();
        for _ in 0..100 {
            if std::fs::read_to_string(&marker).is_ok_and(|s| s == "한글 테스트") {
                std::fs::remove_file(marker).unwrap();
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("Updater process timed out");
    }
    #[test]
    fn release_channel_accepts_only_verified_new_stable_installers() {
        let dir = std::env::temp_dir().join(format!("NoteXX-updater-check-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let script = format!(
            "{}\n{}",
            r#"
function Invoke-RestMethod {
    $v=$env:FIXTURE
    if ($v -eq 'current') {$v='1.2.0'} else {$v='1.3.0'}
    $name="NoteXX-$v-x64.msix"
    if($env:FIXTURE -eq 'oldmsi') {$name="NoteXX-$v-x64.msi"}
    $url="https://github.com/minjjKang/NoteXX/releases/download/v$v/$name"
    if($env:FIXTURE -eq 'redirect') {$url='https://example.invalid/file'}
    @{tag_name="v$v";prerelease=($env:FIXTURE -eq 'preview');assets=@(@{name=$name;browser_download_url=$url;size=3;digest='sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad'})}
}
function Invoke-WebRequest {
    param([switch]$UseBasicParsing,$Uri,$OutFile,$TimeoutSec)
    $value=if($env:FIXTURE -eq 'corrupt'){'xyz'}else{'abc'}
    [IO.File]::WriteAllText($OutFile,$value)
}
"#,
            include_str!("../scripts/check-update.ps1")
        );
        let check = |case: &str| {
            shell(&script)
                .env("LOCALAPPDATA", &dir)
                .env("NOTEXX_VERSION", "1.2.0")
                .env("FIXTURE", case)
                .output()
                .unwrap()
        };
        let path = dir.join(r"NoteXX\Updates\NoteXX-1.3.0-x64.msix");
        for case in ["corrupt", "preview", "redirect", "oldmsi"] {
            assert!(!check(case).status.success());
            assert!(!path.exists());
        }
        assert_eq!(
            String::from_utf8_lossy(&check("current").stdout).trim(),
            "current"
        );
        let valid = check("valid");
        assert!(
            valid.status.success(),
            "{}",
            String::from_utf8_lossy(&valid.stderr)
        );
        assert!(valid.stdout.starts_with(b"v1.3.0 "));
        assert_eq!(std::fs::read(&path).unwrap(), b"abc");
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(path.parent().unwrap()).unwrap();
        std::fs::remove_dir(dir.join("NoteXX")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
