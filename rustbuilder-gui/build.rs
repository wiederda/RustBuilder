fn main() {
    println!("cargo:rerun-if-changed=assets/rustbuilder.ico");
    println!("cargo:rerun-if-env-changed=CARGO_ENCODED_RUSTFLAGS");
    // Beim Build/Release durch RustBuilder liefert dessen eigene `.res`-Datei
    // VersionInfo und Icon. Ein zusaetzliches winresource-VERSIONINFO wuerde
    // sonst zu CVT1100 (doppelte Ressource) fuehren.
    let linked_resource = std::env::var("CARGO_ENCODED_RUSTFLAGS")
        .map(|flags| {
            flags.split('\x1f').any(|part| {
                part.strip_prefix("link-arg=")
                    .is_some_and(|arg| arg.to_ascii_lowercase().ends_with(".res"))
            })
        })
        .unwrap_or(false);
    if linked_resource {
        return;
    }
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
