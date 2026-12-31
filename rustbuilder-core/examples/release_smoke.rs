//! Manueller Smoke-Test der vollständigen Release-Pipeline (nicht Teil der Testsuite).

use rustbuilder_core::{
    AppSettings, FileMode, ProjectConfig, ReleaseFile, ReleaseObserver, ReleaseOptions,
    build::BuildLine, plan_release, run_release,
};
use std::sync::atomic::AtomicBool;

struct Printer;

impl ReleaseObserver for Printer {
    fn on_progress(&mut self, percent: u8, stage: &str) {
        println!("[{percent:>3}%] {stage}");
    }

    fn on_log(&mut self, level: &str, message: &str) {
        println!("  [{level}] {message}");
    }
}

fn main() {
    let _ = std::mem::size_of::<BuildLine>();
    let root = std::env::temp_dir().join("rustbuilder_release_smoke");
    let _ = std::fs::remove_dir_all(&root);
    let project = root.join("smokeapp");
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::create_dir_all(project.join("assets")).unwrap();
    std::fs::write(
        project.join("Cargo.toml"),
        "[package]\nname = \"smokeapp\"\nversion = \"1.2.3\"\nedition = \"2021\"\n",
    )
    .unwrap();
    std::fs::write(
        project.join("src/main.rs"),
        "fn main() { println!(\"Hallo aus SmokeApp\"); }\n",
    )
    .unwrap();
    std::fs::write(project.join("README.md"), "# SmokeApp\n").unwrap();
    std::fs::write(project.join("LICENSE"), "MIT\n").unwrap();
    std::fs::copy(
        r"C:\_Lokale_Daten_ungesichert\source\GitHub\rust\VBX-Editor\assets\app_icon.ico",
        project.join("assets/app.ico"),
    )
    .unwrap();

    let mut config = ProjectConfig::starter(&project, "smokeapp", "smokeapp");
    config.project.name = "SmokeApp".to_owned();
    config.windows.product_name = "SmokeApp".to_owned();
    config.windows.file_description = "Smoke-Test-Anwendung".to_owned();
    config.windows.company_name = "RustBuilder Test".to_owned();
    config.windows.copyright = "Copyright 2026 RustBuilder Test".to_owned();
    config.windows.icon = "assets/app.ico".to_owned();
    config.release.zip = true;
    config.release.zip_name = "{project}-{version}-{target}.zip".to_owned();
    config.release.exe_mode = FileMode::Both;
    config.release.files = vec![
        ReleaseFile {
            source: "README.md".to_owned(),
            destination: "README.md".to_owned(),
            mode: FileMode::Zip,
        },
        ReleaseFile {
            source: "LICENSE".to_owned(),
            destination: "LICENSE".to_owned(),
            mode: FileMode::Both,
        },
    ];
    config.save_to_project(&project).unwrap();
    println!(
        "Konfiguration: {}",
        ProjectConfig::config_path(&project).display()
    );

    let settings = AppSettings {
        release_root: root.join("release").to_string_lossy().into_owned(),
        ..Default::default()
    };
    let cancel = AtomicBool::new(false);
    let mut observer = Printer;
    let manifest_before = std::fs::read_to_string(project.join("Cargo.toml")).unwrap();
    let result = run_release(
        &project,
        &settings,
        ReleaseOptions {
            overwrite_existing_dir: false,
        },
        &cancel,
        &mut observer,
    );
    match result {
        Ok(result) => {
            // Release darf die Projektversion (Cargo.toml) nicht verändern.
            assert_eq!(
                std::fs::read_to_string(project.join("Cargo.toml")).unwrap(),
                manifest_before,
                "Release hat die Cargo.toml verändert"
            );
            println!("ERGEBNIS: {} v{}", result.project, result.version);
            println!("Release-Verzeichnis: {}", result.release_dir.display());
            for file in &result.files {
                println!(
                    "  {} ({} Bytes, {}, Upload: {:?}, ZIP: {}, SHA256: {})",
                    file.relative_path,
                    file.size,
                    file.origin_label(),
                    file.upload_name,
                    file.in_zip,
                    &file.sha256[..16]
                );
            }
            let zip = result.zip_path.clone().unwrap();
            let names = rust_core_archive::list_zip_names(&zip).unwrap();
            println!("ZIP-Einträge: {names:?}");
            let checksums = std::fs::read_to_string(&result.checksums_path).unwrap();
            println!("SHA256SUMS.txt:\n{checksums}");
            let plan = plan_release(
                &config,
                &project,
                &result.exe_path,
                "smokeapp",
                "1.2.3",
                &result.target,
            )
            .unwrap();
            println!("Erwartete Assets: {:?}", plan.expected_asset_names());
            println!("EXE: {}", result.exe_path.display());

            // Tatsächlich in der EXE eingebettete Windows-Ressourcen prüfen.
            let script = format!(
                "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; \
                 $v=(Get-Item -LiteralPath '{}').VersionInfo; \
                 \"ProductName=$($v.ProductName)\"; \
                 \"FileDescription=$($v.FileDescription)\"; \
                 \"FileVersion=$($v.FileVersion)\"; \
                 \"ProductVersion=$($v.ProductVersion)\"; \
                 \"CompanyName=$($v.CompanyName)\"; \
                 \"LegalCopyright=$($v.LegalCopyright)\"; \
                 \"OriginalFilename=$($v.OriginalFilename)\"; \
                 \"InternalName=$($v.InternalName)\"",
                result.exe_path.display()
            );
            let output = std::process::Command::new("powershell")
                .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                .output()
                .unwrap();
            let info = String::from_utf8_lossy(&output.stdout);
            println!("EXE-VersionInfo:\n{info}");
            assert!(
                info.contains("ProductName=SmokeApp"),
                "ProductName fehlt in EXE"
            );
            assert!(
                info.contains("FileVersion=1.2.3.0"),
                "FileVersion fehlt in EXE"
            );
            assert!(
                info.contains("OriginalFilename=smokeapp.exe"),
                "OriginalFilename fehlt in EXE"
            );
            assert!(
                info.contains("CompanyName=RustBuilder Test"),
                "CompanyName fehlt in EXE"
            );
        }
        Err(error) => {
            eprintln!("FEHLER: {error}");
            std::process::exit(1);
        }
    }
}
