fn main() {
    println!("cargo:rerun-if-changed=assets/app.manifest");
    println!("cargo:rerun-if-changed=assets/notexx.png");
    println!("cargo:rerun-if-changed=assets/notexx-pro.png");
    embedinator::ResourceBuilder::from_env()
        .add_string("ProductName", "NoteXX")
        .add_string("OriginalFilename", "NoteXX.exe")
        .add_string("InternalName", "NoteXX")
        .add_manifest(include_str!("assets/app.manifest"))
        .add_icon(
            1,
            embedinator::Icon::from_png_bytes(include_bytes!("assets/notexx.png").to_vec()),
        )
        .add_icon(
            2,
            embedinator::Icon::from_png_bytes(include_bytes!("assets/notexx-pro.png").to_vec()),
        )
        .finish();
}
