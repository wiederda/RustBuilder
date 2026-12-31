//! Windows-Ressourcen und Cargo-Release-Build.

use crate::config::WindowsSection;
use crate::project::{cargo_program, host_target};
use crate::version::{parse_version, windows_version};
use rust_core_error::{CoreError, Result};
use rust_core_process::execution::configure_hidden_console;
use rust_core_process::output::execute_and_capture_hidden;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;
use std::time::Instant;

/// Eine Ausgabezeile des Cargo-Builds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildLine {
    pub text: String,
    pub is_stderr: bool,
}

/// Parameter für den Cargo-Release-Build eines Projekts.
#[derive(Debug, Clone)]
pub struct CargoBuildRequest {
    pub project_dir: PathBuf,
    pub manifest_path: PathBuf,
    pub target_directory: PathBuf,
    pub package: String,
    pub bin: String,
    pub target: String,
}

impl CargoBuildRequest {
    pub fn effective_target(&self) -> String {
        if self.target.trim().is_empty() {
            host_target()
        } else {
            self.target.trim().to_owned()
        }
    }

    /// Pfad der erwarteten Release-EXE.
    pub fn binary_path(&self) -> PathBuf {
        let target = self.effective_target();
        self.target_directory
            .join(&target)
            .join("release")
            .join(format!("{}.exe", self.bin))
    }

    /// Arbeitsverzeichnis für generierte Ressourcendateien.
    pub fn resource_dir(&self) -> PathBuf {
        self.target_directory.join("rustbuilder")
    }
}

/// Escaped einen Text für einen RC-String.
pub fn escape_rc_string(value: &str) -> String {
    let mut result = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => result.push_str("\\\\"),
            '"' => result.push_str("\\\""),
            '\r' => {}
            '\n' => result.push_str("\\n"),
            other => result.push(other),
        }
    }
    result
}

/// Erzeugt den Inhalt einer Windows-Ressourcendatei (`.rc`) mit Icon.
///
/// Enthalten sind Datei- und Produktversion, interner Name und
/// Originaldateiname (automatisch abgeleitet) sowie die konfigurierten
/// Angaben Produktname, Dateibeschreibung, Firmenname und Copyright. Leere
/// optionale Angaben werden ausgelassen; es werden keine Ersatzwerte
/// eingesetzt.
pub fn generate_rc(
    windows: &WindowsSection,
    version: &str,
    bin_name: &str,
    icon_path: &Path,
) -> Result<String> {
    generate_rc_with_icon(windows, version, bin_name, Some(icon_path))
}

/// Wie [`generate_rc`], aber mit optionalem Icon.
///
/// Ist `icon_path` `None`, wird keine `ICON`-Ressource geschrieben.
pub fn generate_rc_with_icon(
    windows: &WindowsSection,
    version: &str,
    bin_name: &str,
    icon_path: Option<&Path>,
) -> Result<String> {
    let parsed = parse_version(version)?;
    let version_text = windows_version(&parsed);
    let file_version = format!("{},{},{},0", parsed.major, parsed.minor, parsed.patch);
    let original_filename = format!("{bin_name}.exe");
    let mut content = String::from("#pragma code_page(65001)\n\n");
    if let Some(icon_path) = icon_path {
        let icon = escape_rc_string(&icon_path.to_string_lossy());
        content.push_str(&format!("1 ICON \"{icon}\"\n\n"));
    }
    content.push_str(&format!(
        "1 VERSIONINFO\n\
         FILEVERSION {file_version}\n\
         PRODUCTVERSION {file_version}\n\
         FILEFLAGSMASK 0x3fL\n\
         FILEFLAGS 0x0L\n\
         FILEOS 0x40004L\n\
         FILETYPE 0x1L\n\
         FILESUBTYPE 0x0L\n\
         BEGIN\n\
         \x20   BLOCK \"StringFileInfo\"\n\
         \x20   BEGIN\n\
         \x20       BLOCK \"040904b0\"\n\
         \x20       BEGIN\n"
    ));
    let mut push_value = |key: &str, value: &str| {
        if !value.trim().is_empty() {
            content.push_str(&format!(
                "\x20           VALUE \"{key}\", \"{}\"\n",
                escape_rc_string(value.trim())
            ));
        }
    };
    push_value("CompanyName", &windows.company_name);
    push_value("FileDescription", &windows.file_description);
    push_value("FileVersion", &version_text);
    push_value("InternalName", bin_name);
    push_value("LegalCopyright", &windows.copyright);
    push_value("OriginalFilename", &original_filename);
    push_value("ProductName", &windows.product_name);
    push_value("ProductVersion", &version_text);
    content.push_str(
        "         \x20       END\n\
         \x20   END\n\
         \x20   BLOCK \"VarFileInfo\"\n\
         \x20   BEGIN\n\
         \x20       VALUE \"Translation\", 0x409, 1200\n\
         \x20   END\n\
         END\n",
    );
    Ok(content)
}

/// Sucht `rc.exe` (Windows-Ressourcencompiler).
///
/// Reihenfolge: Umgebungsvariable `RC`, `PATH` und die installierten
/// Windows-Kits unter `Program Files (x86)`.
pub fn find_rc_exe() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("RC") {
        let path = PathBuf::from(explicit.trim());
        if path.is_file() {
            return Some(path);
        }
    }
    if let Ok(output) = execute_and_capture_hidden("where", &["rc.exe"])
        && output.success
    {
        for line in output.stdout.lines() {
            let candidate = PathBuf::from(line.trim());
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let kits_root = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = std::fs::read_dir(kits_root)
        .ok()?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_dir())
        .collect();
    versions.sort();
    for version in versions.into_iter().rev() {
        for arch in ["x64", "x86", "arm64"] {
            let candidate = version.join(arch).join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Kompiliert die generierte `.rc`-Datei zu einer `.res`-Datei.
pub fn compile_resource_file(
    rc_content: &str,
    work_dir: &Path,
    file_stem: &str,
    rc_exe: &Path,
) -> Result<PathBuf> {
    std::fs::create_dir_all(work_dir).map_err(|error| {
        CoreError::Filesystem(format!(
            "Ressourcenverzeichnis '{}' kann nicht erstellt werden: {error}",
            work_dir.display()
        ))
    })?;
    let rc_path = work_dir.join(format!("{file_stem}.rc"));
    let res_path = work_dir.join(format!("{file_stem}.res"));
    std::fs::write(&rc_path, rc_content).map_err(|error| {
        CoreError::Filesystem(format!(
            "Ressourcendatei '{}' kann nicht geschrieben werden: {error}",
            rc_path.display()
        ))
    })?;
    if res_path.exists() {
        let _ = std::fs::remove_file(&res_path);
    }
    let output = execute_and_capture_hidden(
        &rc_exe.to_string_lossy(),
        &[
            "/nologo",
            "/fo",
            &res_path.to_string_lossy(),
            &rc_path.to_string_lossy(),
        ],
    )?;
    if !output.success {
        let details = format!("{}{}", output.stdout.trim(), output.stderr.trim());
        return Err(CoreError::Process(format!(
            "Windows-Ressourcen konnten nicht kompiliert werden: {details}"
        )));
    }
    if !res_path.is_file() {
        return Err(CoreError::Process(
            "Windows-Ressourcencompiler hat keine .res-Datei erzeugt".to_owned(),
        ));
    }
    Ok(res_path)
}

/// Bereitet die Windows-Ressourcen vor und liefert die `.res`-Datei.
///
/// Auf Nicht-Windows-Hosts wird `Ok(None)` geliefert, da Windows-Builds dort
/// nicht unterstützt werden.
pub fn prepare_windows_resources(
    request: &CargoBuildRequest,
    windows: &WindowsSection,
    version: &str,
) -> Result<Option<PathBuf>> {
    prepare_windows_resources_named(request, windows, version, &request.bin)
}

/// Wie [`prepare_windows_resources`], verwendet aber einen frei wählbaren
/// Namen für die `.rc`/`.res`-Dateien im gemeinsamen Ressourcenverzeichnis.
///
/// Für mehrere Binaries desselben Pakets kann derselbe Name verwendet werden,
/// damit die Rustflags (Link-Argument auf die `.res`-Datei) identisch bleiben
/// und Cargo Abhängigkeiten nicht erneut übersetzt.
pub fn prepare_windows_resources_named(
    request: &CargoBuildRequest,
    windows: &WindowsSection,
    version: &str,
    resource_name: &str,
) -> Result<Option<PathBuf>> {
    if !cfg!(windows) {
        return Ok(None);
    }
    let target = request.effective_target();
    if !target.contains("windows") {
        return Err(CoreError::Validation(format!(
            "Windows-Ressourcen werden nur für Windows-Ziele unterstützt: {target}"
        )));
    }
    // Das Icon ist optional. Fehlt es oder ist es ungültig, wird es nicht
    // eingebettet; der Build läuft mit den übrigen Ressourcen weiter.
    let icon = match crate::metadata::resolve_icon(&request.project_dir, &windows.icon) {
        Ok(icon) => icon,
        Err(reason) => {
            rust_core_logging::levels::warn(&format!("{reason} - es wird kein Icon eingebettet"));
            None
        }
    };
    let rc_content = generate_rc_with_icon(windows, version, &request.bin, icon.as_deref())?;
    let rc_exe = find_rc_exe().ok_or_else(|| {
        CoreError::Process(
            "Windows-Ressourcencompiler rc.exe wurde nicht gefunden (Windows SDK erforderlich)"
                .to_owned(),
        )
    })?;
    let res = compile_resource_file(
        &rc_content,
        &request.resource_dir(),
        &format!("resources-{}", sanitize_file_stem(resource_name)),
        &rc_exe,
    )?;
    Ok(Some(res))
}

fn sanitize_file_stem(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect()
}

/// Baut die Cargo-Argumente für den Release-Build.
pub fn cargo_build_args(request: &CargoBuildRequest) -> Vec<String> {
    let mut args = vec![
        "build".to_owned(),
        "--release".to_owned(),
        "--manifest-path".to_owned(),
        request.manifest_path.to_string_lossy().into_owned(),
        "--target".to_owned(),
        request.effective_target(),
        "--bin".to_owned(),
        request.bin.clone(),
    ];
    if !request.package.trim().is_empty() {
        args.push("--package".to_owned());
        args.push(request.package.trim().to_owned());
    }
    args
}

/// Kombiniert vorhandene Rustflags mit einem Link-Argument für die `.res`-Datei.
///
/// Verwendet das zeichengetrennte Format von `CARGO_ENCODED_RUSTFLAGS`, damit
/// Pfade mit Leerzeichen sicher übergeben werden.
pub fn encoded_rustflags_with_resource(resource: Option<&Path>) -> Option<String> {
    let resource = resource?;
    let existing: Vec<String> = if let Ok(encoded) = std::env::var("CARGO_ENCODED_RUSTFLAGS") {
        encoded
            .split('\x1f')
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect()
    } else if let Ok(flags) = std::env::var("RUSTFLAGS") {
        flags.split_whitespace().map(str::to_owned).collect()
    } else {
        Vec::new()
    };
    let mut tokens = existing;
    tokens.push("-C".to_owned());
    tokens.push(format!("link-arg={}", resource.to_string_lossy()));
    Some(tokens.join("\x1f"))
}

/// Startet den Cargo-Release-Build und liefert Ausgabezeilen live zurück.
///
/// `on_output` wird für jede Ausgabezeile aufgerufen. Bei gesetztem `cancel`
/// wird der Cargo-Prozess beendet und ein Fehler geliefert.
pub fn run_cargo_build(
    request: &CargoBuildRequest,
    resource: Option<&Path>,
    cancel: &AtomicBool,
    on_output: &mut dyn FnMut(BuildLine),
) -> Result<()> {
    let args = cargo_build_args(request);
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    rust_core_process::arguments::validate_args(&arg_refs)?;

    let mut command = Command::new(cargo_program());
    command
        .args(&args)
        .current_dir(&request.project_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    configure_hidden_console(&mut command);
    if let Some(flags) = encoded_rustflags_with_resource(resource) {
        command.env("CARGO_ENCODED_RUSTFLAGS", flags);
        command.env_remove("RUSTFLAGS");
    }

    let mut child = command.spawn().map_err(|error| {
        CoreError::Process(format!(
            "Cargo konnte nicht gestartet werden ('{}'): {error}",
            cargo_program()
        ))
    })?;

    let (sender, receiver) = mpsc::channel::<BuildLine>();
    let stdout_handle = child.stdout.take();
    let stderr_handle = child.stderr.take();
    let stdout_sender = sender.clone();
    let stdout_thread = std::thread::spawn(move || {
        if let Some(stream) = stdout_handle {
            read_lines(stream, false, &stdout_sender);
        }
    });
    let stderr_thread = std::thread::spawn(move || {
        if let Some(stream) = stderr_handle {
            read_lines(stream, true, &sender);
        }
    });

    let mut cancelled = false;
    let started = Instant::now();
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            let _ = child.kill();
            break child.wait().map_err(|error| {
                CoreError::Process(format!("Cargo-Prozess kann nicht beendet werden: {error}"))
            })?;
        }
        while let Ok(line) = receiver.try_recv() {
            on_output(line);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(error) => {
                return Err(CoreError::Process(format!(
                    "Cargo-Prozessstatus kann nicht gelesen werden: {error}"
                )));
            }
        }
        // Sehr lange Builds ohne Ausgabe sollen nicht als hängend gelten;
        // die Schleife läuft weiter, bis Cargo endet oder abgebrochen wird.
        let _ = started.elapsed();
    };

    let _ = stdout_thread.join();
    let _ = stderr_thread.join();
    while let Ok(line) = receiver.try_recv() {
        on_output(line);
    }

    if cancelled {
        return Err(CoreError::Process(
            "Build wurde durch den Benutzer abgebrochen".to_owned(),
        ));
    }
    if !status.success() {
        let code = status
            .code()
            .map(|code| code.to_string())
            .unwrap_or_else(|| "unbekannt".to_owned());
        return Err(CoreError::Process(format!(
            "Cargo-Build fehlgeschlagen (Exit-Code {code})"
        )));
    }
    Ok(())
}

fn read_lines<R: std::io::Read>(stream: R, is_stderr: bool, sender: &mpsc::Sender<BuildLine>) {
    let reader = BufReader::new(stream);
    for line in reader.lines() {
        match line {
            Ok(text) => {
                let _ = sender.send(BuildLine { text, is_stderr });
            }
            Err(_) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn windows_section() -> WindowsSection {
        WindowsSection {
            product_name: "DiskSize".to_owned(),
            file_description: "Verzeichnisgrößen ermitteln".to_owned(),
            company_name: "Eigener \"Hersteller\"".to_owned(),
            copyright: "Copyright 2026".to_owned(),
            icon: "assets/app.ico".to_owned(),
        }
    }

    #[test]
    fn generates_rc_with_version_and_metadata() {
        let rc = generate_rc(
            &windows_section(),
            "1.2.0",
            "disksize-gui",
            Path::new(r"C:\Projekt\assets\app.ico"),
        )
        .unwrap();
        assert!(rc.contains("FILEVERSION 1,2,0,0"));
        assert!(rc.contains("PRODUCTVERSION 1,2,0,0"));
        assert!(rc.contains("VALUE \"FileVersion\", \"1.2.0.0\""));
        assert!(rc.contains("VALUE \"ProductVersion\", \"1.2.0.0\""));
        assert!(rc.contains("VALUE \"ProductName\", \"DiskSize\""));
        assert!(rc.contains("VALUE \"FileDescription\", \"Verzeichnisgrößen ermitteln\""));
        assert!(rc.contains("VALUE \"CompanyName\", \"Eigener \\\"Hersteller\\\"\""));
        assert!(rc.contains("VALUE \"LegalCopyright\", \"Copyright 2026\""));
        assert!(rc.contains("VALUE \"OriginalFilename\", \"disksize-gui.exe\""));
        assert!(rc.contains("1 ICON \"C:\\\\Projekt\\\\assets\\\\app.ico\""));
        assert!(rc.starts_with("#pragma code_page(65001)"));
    }

    #[test]
    fn generates_rc_with_placeholder_version_only_from_cargo() {
        let rc = generate_rc(
            &windows_section(),
            "0.1.0",
            "demo",
            Path::new("/tmp/demo.ico"),
        )
        .unwrap();
        assert!(rc.contains("FILEVERSION 0,1,0,0"));
        assert!(generate_rc(&windows_section(), "keine-version", "demo", Path::new("x")).is_err());
    }

    #[test]
    fn omits_missing_optional_metadata_and_icon() {
        let windows = WindowsSection::default();
        let rc = generate_rc_with_icon(&windows, "1.2.3", "demo", None).unwrap();
        assert!(!rc.contains("ICON"));
        assert!(!rc.contains("CompanyName"));
        assert!(!rc.contains("FileDescription"));
        assert!(!rc.contains("LegalCopyright"));
        assert!(!rc.contains("ProductName"));
        assert!(rc.contains("FILEVERSION 1,2,3,0"));
        assert!(rc.contains("PRODUCTVERSION 1,2,3,0"));
        assert!(rc.contains("VALUE \"FileVersion\", \"1.2.3.0\""));
        assert!(rc.contains("VALUE \"ProductVersion\", \"1.2.3.0\""));
        assert!(rc.contains("VALUE \"OriginalFilename\", \"demo.exe\""));
        assert!(rc.contains("VALUE \"InternalName\", \"demo\""));
    }

    #[test]
    fn omits_only_empty_configured_fields() {
        let windows = WindowsSection {
            product_name: "Demo".to_owned(),
            file_description: String::new(),
            company_name: "Firma".to_owned(),
            copyright: "   ".to_owned(),
            icon: String::new(),
        };
        let rc = generate_rc_with_icon(&windows, "2.0.0", "app", None).unwrap();
        assert!(rc.contains("VALUE \"ProductName\", \"Demo\""));
        assert!(rc.contains("VALUE \"CompanyName\", \"Firma\""));
        assert!(!rc.contains("FileDescription"));
        assert!(!rc.contains("LegalCopyright"));
        assert!(!rc.contains("ICON"));
    }

    #[test]
    fn builds_cargo_arguments() {
        let request = CargoBuildRequest {
            project_dir: PathBuf::from(r"C:\proj"),
            manifest_path: PathBuf::from(r"C:\proj\Cargo.toml"),
            target_directory: PathBuf::from(r"C:\proj\target"),
            package: "gui".to_owned(),
            bin: "app".to_owned(),
            target: "x86_64-pc-windows-msvc".to_owned(),
        };
        let args = cargo_build_args(&request);
        assert_eq!(
            args,
            vec![
                "build",
                "--release",
                "--manifest-path",
                r"C:\proj\Cargo.toml",
                "--target",
                "x86_64-pc-windows-msvc",
                "--bin",
                "app",
                "--package",
                "gui"
            ]
        );
        assert_eq!(
            request.binary_path(),
            PathBuf::from(r"C:\proj\target\x86_64-pc-windows-msvc\release\app.exe")
        );
    }

    #[cfg(windows)]
    fn minimal_ico() -> Vec<u8> {
        let image_size: u32 = 48;
        let mut ico = Vec::new();
        ico.extend_from_slice(&[0, 0, 1, 0, 1, 0]); // ICONDIR
        ico.extend_from_slice(&[1, 1, 0, 0, 1, 0, 32, 0]); // 1x1, 32 bpp
        ico.extend_from_slice(&image_size.to_le_bytes());
        ico.extend_from_slice(&22u32.to_le_bytes());
        let mut bmp = Vec::new();
        bmp.extend_from_slice(&40u32.to_le_bytes()); // BITMAPINFOHEADER
        bmp.extend_from_slice(&1i32.to_le_bytes()); // width
        bmp.extend_from_slice(&2i32.to_le_bytes()); // height (XOR + AND)
        bmp.extend_from_slice(&1u16.to_le_bytes()); // planes
        bmp.extend_from_slice(&32u16.to_le_bytes()); // bit count
        bmp.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
        bmp.extend_from_slice(&8u32.to_le_bytes()); // image size
        bmp.extend_from_slice(&[0u8; 16]); // ppm + clr used/important
        bmp.extend_from_slice(&[255, 0, 0, 255]); // XOR pixel
        bmp.extend_from_slice(&[0, 0, 0, 0]); // AND mask
        assert_eq!(bmp.len(), 48);
        ico.extend_from_slice(&bmp);
        ico
    }

    #[cfg(windows)]
    #[test]
    fn builds_exe_with_configured_windows_resources() {
        if find_rc_exe().is_none() {
            eprintln!("rc.exe nicht vorhanden – EXE-Ressourcentest übersprungen");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join("assets")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"resdemo\"\nversion = \"1.2.3\"\nedition = \"2021\"\n\n[workspace]\n",
        )
        .unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(root.join("assets/app.ico"), minimal_ico()).unwrap();
        let manifest_before = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();

        let target = host_target();
        let target_directory = PathBuf::from(
            crate::project::load_cargo_metadata(root)
                .unwrap()
                .target_directory,
        );
        let request = CargoBuildRequest {
            project_dir: root.to_path_buf(),
            manifest_path: root.join("Cargo.toml"),
            target_directory,
            package: "resdemo".to_owned(),
            bin: "resdemo".to_owned(),
            target: target.clone(),
        };
        let windows = WindowsSection {
            product_name: "ResDemo".to_owned(),
            file_description: "Ressourcen-Test".to_owned(),
            company_name: "Testfirma".to_owned(),
            copyright: "Copyright 2026 Testfirma".to_owned(),
            icon: "assets/app.ico".to_owned(),
        };
        let resource = prepare_windows_resources(&request, &windows, "1.2.3")
            .unwrap()
            .expect("Windows-Ressourcen erwartet");
        let cancel = AtomicBool::new(false);
        let mut lines = Vec::new();
        run_cargo_build(&request, Some(&resource), &cancel, &mut |line| {
            lines.push(line.text);
        })
        .unwrap_or_else(|error| panic!("Build fehlgeschlagen: {error}\n{}", lines.join("\n")));
        let exe = request.binary_path();
        assert!(exe.is_file(), "EXE fehlt: {}", exe.display());

        // Build darf die Cargo.toml und damit die Version nicht verändern.
        assert_eq!(
            std::fs::read_to_string(root.join("Cargo.toml")).unwrap(),
            manifest_before
        );

        let script = format!(
            "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; \
             $v=(Get-Item -LiteralPath '{}').VersionInfo; \
             $v.ProductName; $v.FileDescription; $v.FileVersion; $v.ProductVersion; \
             $v.CompanyName; $v.LegalCopyright; $v.OriginalFilename; $v.InternalName",
            exe.display()
        );
        let output = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "PowerShell-VersionInfo fehlgeschlagen"
        );
        let text = String::from_utf8_lossy(&output.stdout);
        let values: Vec<&str> = text.lines().map(str::trim).collect();
        assert_eq!(values[0], "ResDemo", "ProductName: {text}");
        assert_eq!(values[1], "Ressourcen-Test", "FileDescription: {text}");
        assert!(
            values[2].starts_with("1.2.3") || values[2].starts_with("1.2.3.0"),
            "FileVersion: {text}"
        );
        assert!(
            values[3].starts_with("1.2.3") || values[3].starts_with("1.2.3.0"),
            "ProductVersion: {text}"
        );
        assert_eq!(values[4], "Testfirma", "CompanyName: {text}");
        assert_eq!(
            values[5], "Copyright 2026 Testfirma",
            "LegalCopyright: {text}"
        );
        assert_eq!(values[6], "resdemo.exe", "OriginalFilename: {text}");
        assert_eq!(values[7], "resdemo", "InternalName: {text}");
        let _ = target;
    }

    #[cfg(windows)]
    #[test]
    fn builds_exe_without_icon_and_optional_metadata() {
        if find_rc_exe().is_none() {
            eprintln!("rc.exe nicht vorhanden – EXE-Ressourcentest übersprungen");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"minimaldemo\"\nversion = \"0.4.0\"\nedition = \"2021\"\n\n[workspace]\n",
        )
        .unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
        let target_directory = PathBuf::from(
            crate::project::load_cargo_metadata(root)
                .unwrap()
                .target_directory,
        );
        let request = CargoBuildRequest {
            project_dir: root.to_path_buf(),
            manifest_path: root.join("Cargo.toml"),
            target_directory,
            package: "minimaldemo".to_owned(),
            bin: "minimaldemo".to_owned(),
            target: host_target(),
        };
        let windows = WindowsSection {
            icon: "fehlt.ico".to_owned(),
            ..Default::default()
        };
        let resource = prepare_windows_resources(&request, &windows, "0.4.0")
            .unwrap()
            .expect("Windows-Ressourcen erwartet");
        let rc = generate_rc_with_icon(&windows, "0.4.0", "minimaldemo", None).unwrap();
        assert!(!rc.contains("ICON"));
        let cancel = AtomicBool::new(false);
        run_cargo_build(&request, Some(&resource), &cancel, &mut |_| {}).unwrap();
        let exe = request.binary_path();
        assert!(exe.is_file());
        let script = format!(
            "$v=(Get-Item -LiteralPath '{}').VersionInfo; $v.FileVersion; $v.ProductName; $v.CompanyName",
            exe.display()
        );
        let output = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .unwrap();
        assert!(output.status.success());
        let text = String::from_utf8_lossy(&output.stdout);
        let values: Vec<&str> = text.lines().map(str::trim).collect();
        assert!(values[0].starts_with("0.4.0"), "FileVersion: {text}");
        assert_eq!(values[1], "", "ProductName muss leer bleiben: {text}");
        assert_eq!(values[2], "", "CompanyName muss leer bleiben: {text}");
    }

    #[test]
    fn encodes_resource_link_argument() {
        let flags = encoded_rustflags_with_resource(Some(Path::new(
            r"C:\target dir\rustbuilder\resources.res",
        )))
        .unwrap();
        assert!(flags.contains("-C\x1flink-arg=C:\\target dir\\rustbuilder\\resources.res"));
        assert!(encoded_rustflags_with_resource(None).is_none());
    }
}
