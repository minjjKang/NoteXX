use std::{
    ffi::c_void,
    fs, io,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::Command,
    ptr::{null, null_mut},
    sync::mpsc::{self, Receiver},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::HWND,
        Networking::WinHttp::*,
        Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE},
        UI::WindowsAndMessaging::{PostMessageW, WM_APP},
    },
};

const LATEST: &str = "/minjjKang/NoteXX/releases/latest/download/latest.json";
const INVALID: &str = "업데이트 정보(latest.json)가 올바르지 않습니다.";
const MAX_MSI: usize = 50 * 1024 * 1024;

struct Handle(*mut c_void);
impl Handle {
    fn new(raw: *mut c_void) -> io::Result<Self> {
        if raw.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(raw))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}

fn get(path: &str, limit: usize) -> io::Result<Vec<u8>> {
    let path = crate::document::wide(path);
    // Synchronous handles stay on the worker. WinHTTP follows GitHub's HTTPS redirects.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("NoteXX"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ))?;
        if WinHttpSetTimeouts(session.0, 10000, 15000, 15000, 30000) == 0 {
            return Err(io::Error::last_os_error());
        }
        let conn = Handle::new(WinHttpConnect(session.0, w!("github.com"), 443, 0))?;
        let req = Handle::new(WinHttpOpenRequest(
            conn.0,
            w!("GET"),
            path.as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE | WINHTTP_FLAG_REFRESH,
        ))?;
        let mut status = 0u32;
        let mut len = size_of::<u32>() as u32;
        if WinHttpSendRequest(req.0, null(), 0, null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(req.0, null_mut()) == 0
            || WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&raw mut status).cast(),
                &mut len,
                null_mut(),
            ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        if status != 200 {
            return Err(io::Error::other(format!("HTTP {status}")));
        }
        let mut bytes = Vec::new();
        let mut buf = [0u8; 16384];
        loop {
            let mut n = 0;
            if WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n) == 0 {
                return Err(io::Error::last_os_error());
            }
            if n == 0 {
                return Ok(bytes);
            }
            if bytes.len() + n as usize > limit {
                return Err(io::Error::other("다운로드 크기 초과"));
            }
            bytes.extend_from_slice(&buf[..n as usize]);
        }
    }
}

fn sha256(data: &[u8]) -> Result<String, String> {
    let mut hash = [0u8; 32];
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            null(),
            0,
            data.as_ptr(),
            data.len() as u32,
            hash.as_mut_ptr(),
            32,
        )
    };
    if status < 0 {
        return Err(format!("SHA-256 계산 실패 ({status:#x})"));
    }
    use std::fmt::Write;
    let mut hex = String::with_capacity(64);
    for b in hash {
        write!(hex, "{b:02x}").unwrap();
    }
    Ok(hex)
}

#[derive(serde::Deserialize, Debug)]
pub struct Release {
    pub version: String,
    pub sha256: String,
    size: usize,
    url: String,
}
type Outcome = Result<Option<Release>, String>;

fn version(s: &str) -> Result<[u32; 3], String> {
    let mut parts = s.split('.');
    let mut numbers = [0; 3];
    for n in &mut numbers {
        let part = parts.next().ok_or(INVALID)?;
        *n = part.parse::<u32>().map_err(|_| INVALID)?;
        if part != n.to_string() {
            return Err(INVALID.into());
        }
    }
    if parts.next().is_some() {
        return Err(INVALID.into());
    }
    Ok(numbers)
}

fn check(
    current: &str,
    fetch: impl Fn(&str, usize) -> io::Result<Vec<u8>>,
    save: impl FnOnce(&str, &[u8]) -> io::Result<()>,
) -> Outcome {
    let json =
        fetch(LATEST, 16384).map_err(|e| format!("업데이트 정보 조회 실패 (latest.json)\n{e}"))?;
    let release: Release = serde_json::from_slice(&json).map_err(|_| INVALID)?;
    let v = &release.version;
    let name = format!("NoteXX-{v}-x64.msi");
    let path = format!("/minjjKang/NoteXX/releases/download/v{v}/{name}");
    if release.url != format!("https://github.com{path}")
        || !(1..=MAX_MSI).contains(&release.size)
        || release.sha256.len() != 64
        || !release.sha256.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(INVALID.into());
    }
    if version(v)? <= version(current)? {
        return Ok(None);
    }
    let data = fetch(&path, release.size).map_err(|e| format!("설치 파일 다운로드 실패\n{e}"))?;
    if data.len() != release.size || !sha256(&data)?.eq_ignore_ascii_case(&release.sha256) {
        return Err("설치 파일 크기 또는 SHA-256이 일치하지 않습니다.".into());
    }
    save(&name, &data).map_err(|e| format!("설치 파일 저장 실패\n{e}"))?;
    Ok(Some(release))
}

fn save_msi(name: &str, data: &[u8]) -> io::Result<()> {
    let dir = PathBuf::from(
        std::env::var_os("LOCALAPPDATA").ok_or_else(|| io::Error::other("LOCALAPPDATA"))?,
    )
    .join(r"NoteXX\Updates");
    fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&tmp)?;
    let result = io::Write::write_all(&mut file, data);
    drop(file);
    result
        .and_then(|_| fs::rename(&tmp, dir.join(name)))
        .inspect_err(|_| {
            let _ = fs::remove_file(tmp);
        })
}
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
    rx: Receiver<Outcome>,
}
impl Check {
    pub fn start(hwnd: HWND, manual: bool) -> io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let target = hwnd as usize;
        std::thread::Builder::new().spawn(move || {
            let result = check(env!("CARGO_PKG_VERSION"), get, save_msi);
            if tx.send(result).is_ok() {
                unsafe {
                    PostMessageW(target as HWND, WM_APP + 33, 0, 0);
                }
            }
        })?;
        Ok(Self { manual, rx })
    }
    pub fn result(self) -> Outcome {
        self.rx
            .try_recv()
            .map_err(|_| "업데이트 확인 작업이 중단되었습니다.".to_string())?
    }
}
pub fn install(version: &str, hash: &str, silent: bool) -> io::Result<()> {
    shell(include_str!("../scripts/install-update.ps1"))
        .env("NOTEXX_ERROR_UI", std::env::current_exe()?)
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

    const JSON: &str = r#"{
        "version":"1.3.10",
        "url":"https://github.com/minjjKang/NoteXX/releases/download/v1.3.10/NoteXX-1.3.10-x64.msi",
        "sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        "size":3
    }"#;

    #[test]
    fn downloads_only_newer_stable_versions() {
        for current in ["1.3.10", "1.4.0"] {
            assert!(check(
                current,
                |path, _| {
                    assert_eq!(path, LATEST);
                    Ok(JSON.into())
                },
                |_, _| panic!()
            )
            .unwrap()
            .is_none());
        }
        let mut saved = false;
        let r = check(
            "1.3.9",
            |path, limit| {
                if path == LATEST {
                    return Ok(JSON.into());
                }
                assert_eq!(limit, 3);
                assert_eq!(
                    path,
                    "/minjjKang/NoteXX/releases/download/v1.3.10/NoteXX-1.3.10-x64.msi"
                );
                Ok(b"abc".to_vec())
            },
            |name, data| {
                assert_eq!(name, "NoteXX-1.3.10-x64.msi");
                assert_eq!(data, b"abc");
                saved = true;
                Ok(())
            },
        )
        .unwrap()
        .unwrap();
        assert!(saved);
        assert_eq!(r.version, "1.3.10");
    }

    #[test]
    fn rejects_invalid_manifest_before_download() {
        for json in [
            JSON.replace("1.3.10", "1.3.10-rc.1"),
            JSON.replace("github.com", "example.invalid"),
            JSON.replace(".msi", ".msix"),
            JSON.replace(":3", ":52428801"),
            JSON.replace("sha256", "unknown"),
            JSON.replace("ba78", "xxxx"),
            "{}".into(),
        ] {
            assert_eq!(
                check(
                    "1.3.0",
                    |path, _| {
                        assert_eq!(path, LATEST);
                        Ok(json.as_bytes().to_vec())
                    },
                    |_, _| panic!()
                )
                .unwrap_err(),
                INVALID
            );
        }
    }

    #[test]
    fn rejects_wrong_hash_or_size_before_save() {
        for bytes in ["xyz", "ab", "abcd"] {
            assert!(check(
                "1.3.0",
                |path, _| Ok(if path == LATEST { JSON } else { bytes }.into()),
                |_, _| panic!()
            )
            .unwrap_err()
            .contains("SHA-256"));
        }
    }

    #[test]
    fn reports_failed_stage_and_http_status() {
        let error = check(
            "1.3.0",
            |_, _| Err(io::Error::other("HTTP 403")),
            |_, _| panic!(),
        )
        .unwrap_err();
        assert!(error.contains("latest.json") && error.contains("403"));
    }

    #[test]
    #[ignore = "requires a packaged release in dist"]
    fn verify_package() {
        let r = check(
            "0.0.0",
            |path, _| {
                let filename = path.rsplit('/').next().unwrap();
                fs::read(PathBuf::from("dist").join(filename))
            },
            |_, _| Ok(()),
        )
        .unwrap()
        .unwrap();
        assert_eq!(r.version, env!("CARGO_PKG_VERSION"));
    }

    #[test]
    #[ignore = "requires GitHub network access"]
    fn winhttp_release_redirect() {
        let msi = get(
            "/minjjKang/NoteXX/releases/download/v1.4.0/NoteXX-1.4.0-x64.msi",
            524288,
        )
        .unwrap();
        assert_eq!(
            sha256(&msi).unwrap(),
            "6cdf770fe33916b2c8b8ec13c132fb497253168fddc24625bef54ab234dba5cc"
        );
    }
}
