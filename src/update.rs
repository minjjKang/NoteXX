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
    shell(include_str!("../scripts/install-update.ps1"))
        .env("NOTEXX_VERSION", version)
        .env("NOTEXX_HASH", hash)
        .env("NOTEXX_RESTART_HIDDEN", if silent { "1" } else { "0" })
        .env("NOTEXX_PID", std::process::id().to_string())
        .spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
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
    $name="NoteXX-$v-x64.msi"
    if($env:FIXTURE -eq 'msix') {$name="NoteXX-$v-x64.msix"}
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
        let path = dir.join(r"NoteXX\Updates\NoteXX-1.3.0-x64.msi");
        for case in ["corrupt", "preview", "redirect", "msix"] {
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
