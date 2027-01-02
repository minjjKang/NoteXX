use std::{env, path::PathBuf, process::Command};

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").unwrap() == "macos" {
        return build_macos();
    }
    println!("cargo:rerun-if-changed=assets/app.manifest");
    println!("cargo:rerun-if-changed=assets/notexx.ico");
    println!("cargo:rerun-if-changed=assets/notexx-pro.ico");
    // embedinator's add_icon supports only one 256px PNG per group.
    let mut res = embedinator::ResourceBuilder::from_env()
        .add_string("ProductName", "NoteXX")
        .add_string("OriginalFilename", "NoteXX.exe")
        .add_string("InternalName", "NoteXX")
        .add_manifest(include_str!("assets/app.manifest"))
        .compile_to_res();

    let mut next_id = 128;
    add_icon_group(
        &mut res.data,
        1,
        include_bytes!("assets/notexx.ico"),
        &mut next_id,
    );
    add_icon_group(
        &mut res.data,
        2,
        include_bytes!("assets/notexx-pro.ico"),
        &mut next_id,
    );

    let mut path = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("notexx.res");
    res.write_to_file(&path).unwrap();
    // MSVC and the repository's rust-lld accept .res directly. GNU ld needs COFF.
    let flags = env::var("CARGO_ENCODED_RUSTFLAGS").unwrap_or_default();
    if env::var("CARGO_CFG_TARGET_ENV").unwrap() == "gnu" && !flags.contains("linker=rust-lld") {
        let obj = path.with_extension("o");
        let status = Command::new("windres")
            .args(["-J", "res", "-O", "coff"])
            .arg(&path)
            .arg(&obj)
            .status()
            .expect("Install MinGW windres or build with -LocalRust");
        assert!(status.success(), "windres failed");
        path = obj;
    }
    println!("cargo:rustc-link-arg-bins={}", path.display());
}

fn add_icon_group(res: &mut Vec<u8>, id: u16, ico: &[u8], next_id: &mut u16) {
    // In an ICO directory 0 encodes 256 pixels. Both modes must cover the same sizes.
    const SIZES: [u8; 10] = [16, 20, 24, 32, 40, 48, 64, 96, 128, 0];
    assert_eq!(&ico[..6], &[0, 0, 1, 0, SIZES.len() as u8, 0]);
    let mut group = ico[..6].to_vec();
    for (entry, size) in ico[6..6 + 16 * SIZES.len()].chunks_exact(16).zip(SIZES) {
        assert_eq!(&entry[..2], &[size, size]);
        let len = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
        let offset = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
        // RT_GROUP_ICON replaces each ICO file offset with an RT_ICON resource ID.
        group.extend_from_slice(&entry[..12]);
        group.extend(next_id.to_le_bytes());
        resource(res, 3, *next_id, &ico[offset..offset + len]);
        *next_id += 1;
    }
    resource(res, 14, id, &group);
}

// Win32 .res header with numeric type and name, matching embedinator's language.
fn resource(res: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
    res.extend((data.len() as u32).to_le_bytes());
    res.extend(32u32.to_le_bytes());
    for word in [0xffff, kind, 0xffff, id, 0, 0, 0x1010, 0x0409, 0, 0, 0, 0] {
        res.extend(word.to_le_bytes());
    }
    res.extend_from_slice(data);
    res.resize(res.len().next_multiple_of(4), 0);
}

fn build_macos() {
    println!("cargo:rerun-if-changed=src/macos");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("AppKit.o");
    let swift = Command::new("xcrun")
        .args(["--find", "swiftc"])
        .output()
        .unwrap();
    assert!(swift.status.success(), "Install Xcode Command Line Tools");
    let compiler = PathBuf::from(String::from_utf8(swift.stdout).unwrap().trim());
    let libs = compiler.parent().unwrap().join("../lib/swift/macosx");
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        _ => panic!("Unsupported macOS architecture"),
    };
    let mut cmd = Command::new("xcrun");
    cmd.arg("swiftc");
    cmd.args([
        "-parse-as-library",
        "-emit-object",
        "-whole-module-optimization",
        "-module-name",
        "NoteXX",
        "-import-objc-header",
        "src/macos/Bridge.h",
        "-target",
        &format!("{arch}-apple-macosx13.0"),
    ]);
    println!("cargo:rerun-if-env-changed=NOTEXX_SPARKLE_DIR");
    if let Some(dir) = env::var_os("NOTEXX_SPARKLE_DIR") {
        let dir = PathBuf::from(dir);
        cmd.args(["-D", "SPARKLE", "-F"]).arg(&dir);
        println!("cargo:rustc-link-search=framework={}", dir.display());
        println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Frameworks");
    }
    if env::var("PROFILE").unwrap() == "release" {
        cmd.arg("-O");
    } else {
        cmd.args(["-D", "DEBUG"]);
    }
    for entry in std::fs::read_dir("src/macos").unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|s| s == "swift") {
            cmd.arg(path);
        }
    }
    assert!(
        cmd.arg("-o").arg(&out).status().unwrap().success(),
        "Swift compilation failed"
    );
    println!("cargo:rustc-link-search=native={}", libs.display());
    println!("cargo:rustc-link-arg={}", out.display());
    // Optimized SwiftUI views emit OS availability checks after Rust's runtime libraries.
    let resources = Command::new("xcrun")
        .args(["clang", "--print-resource-dir"])
        .output()
        .unwrap();
    assert!(
        resources.status.success(),
        "Cannot locate the Clang runtime"
    );
    let root = String::from_utf8(resources.stdout).unwrap();
    println!(
        "cargo:rustc-link-arg={}/lib/darwin/libclang_rt.osx.a",
        root.trim()
    );
}
