use std::{
    ffi::{c_char, c_void, CStr, CString},
    io,
    os::unix::ffi::OsStrExt,
    path::Path,
};

unsafe extern "C" {
    fn renamex_np(from: *const c_char, to: *const c_char, flags: u32) -> i32;
}

pub fn rename_exclusive(source: &Path, target: &Path) -> io::Result<()> {
    let from = CString::new(source.as_os_str().as_bytes())?;
    let to = CString::new(target.as_os_str().as_bytes())?;
    const RENAME_EXCL: u32 = 4;
    // Both strings are NUL-terminated and live for the duration of renamex_np.
    if unsafe { renamex_np(from.as_ptr(), to.as_ptr(), RENAME_EXCL) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[link(name = "iconv")]
unsafe extern "C" {
    fn iconv_open(to: *const c_char, from: *const c_char) -> *mut c_void;
    fn iconv(
        cd: *mut c_void,
        input: *mut *const u8,
        left: *mut usize,
        output: *mut *mut u8,
        available: *mut usize,
    ) -> usize;
    fn iconv_close(cd: *mut c_void) -> i32;
}

fn convert(input: &[u8], from: &CStr, to: &CStr) -> Option<Vec<u8>> {
    if input.is_empty() {
        return Some(Vec::new());
    }
    // CP949 and UTF-8 are stateless. Even a single-byte input fits in three UTF-8 bytes.
    let mut output = vec![0; input.len() * 3];
    let mut available = output.len();
    let mut left = input.len();
    // iconv advances the local pointers only within the supplied buffer lengths.
    unsafe {
        let cd = iconv_open(to.as_ptr(), from.as_ptr());
        if cd as isize == -1 {
            return None;
        }
        let result = iconv(
            cd,
            &mut input.as_ptr(),
            &mut left,
            &mut output.as_mut_ptr(),
            &mut available,
        );
        iconv_close(cd);
        if result != 0 || left != 0 {
            return None;
        }
    }
    output.truncate(output.len() - available);
    Some(output)
}

pub fn decode_korean(input: &[u8]) -> Option<String> {
    String::from_utf8(convert(input, c"CP949", c"UTF-8")?).ok()
}

pub fn encode_korean(text: &str) -> io::Result<Vec<u8>> {
    convert(text.as_bytes(), c"UTF-8", c"CP949")
        .filter(|data| decode_korean(data).as_deref() == Some(text))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "CP949로 표현할 수 없는 문자가 있습니다. UTF-8을 선택해 주세요.",
            )
        })
}
