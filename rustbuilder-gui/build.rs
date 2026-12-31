fn main() {
    println!("cargo:rerun-if-changed=assets/rustbuilder.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/rustbuilder.ico")
            .set("ProductName", "RustBuilder")
            .set(
                "FileDescription",
                "RustBuilder - Rust-Projekte bauen und veröffentlichen",
            )
            .set("OriginalFilename", "RustBuilder.exe")
            .set("InternalName", "RustBuilder")
            .compile()
            .expect("Windows-Ressourcen (Icon) konnten nicht eingebunden werden");
    }
}
