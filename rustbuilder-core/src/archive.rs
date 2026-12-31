//! Dateiauswahl, ZIP-Erstellung und SHA-256-Prüfsummen für Releases.

use crate::config::{FileMode, ProjectConfig, is_safe_relative_path};
use crate::version::render_template;
use rust_core_archive::{ZipEntry, create_zip};
use rust_core_error::{CoreError, Result};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Name der Prüfsummendatei im Release-Verzeichnis.
pub const CHECKSUM_FILE: &str = "SHA256SUMS.txt";

/// Herkunft einer geplanten Release-Datei.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileOrigin {
    /// Aus dem Cargo-Build erzeugte EXE.
    Executable,
    /// In `rustbuilder.toml` konfigurierte Datei.
    Configured,
    /// Erzeugtes ZIP-Archiv.
    ZipArchive,
    /// Erzeugte Prüfsummendatei.
    Checksum,
}

/// Eine für das Release ausgewählte Datei.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedFile {
    /// Quelldatei auf dem lokalen Dateisystem.
    pub source: PathBuf,
    /// Zielname bzw. relativer Zielpfad im Release-Verzeichnis (mit `/`).
    pub destination: String,
    /// Veröffentlichungsmodus.
    pub mode: FileMode,
    /// Herkunft der Datei.
    pub origin: FileOrigin,
}

impl PlannedFile {
    /// Enthält die Datei im ZIP-Archiv?
    pub fn is_in_zip(&self) -> bool {
        match self.origin {
            FileOrigin::ZipArchive | FileOrigin::Checksum => false,
            FileOrigin::Executable | FileOrigin::Configured => self.mode.is_zip(),
        }
    }

    /// Wird die Datei einzeln auf GitHub hochgeladen?
    pub fn is_uploaded_individually(&self) -> bool {
        match self.origin {
            FileOrigin::Executable | FileOrigin::Configured => self.mode.is_upload(),
            FileOrigin::ZipArchive | FileOrigin::Checksum => true,
        }
    }

    /// Name als GitHub-Release-Asset.
    pub fn upload_name(&self) -> String {
        file_name_of(&self.destination)
    }
}

/// Ergebnis der Dateiauswahl für ein Release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleasePlan {
    pub project: String,
    pub version: String,
    pub target: String,
    /// Erzeugte EXEs der ausgewählten Binaries (in Build-Reihenfolge).
    pub exes: Vec<PlannedFile>,
    pub files: Vec<PlannedFile>,
    pub zip: bool,
    pub zip_name: String,
}

impl ReleasePlan {
    /// Erste geplante EXE (sofern vorhanden).
    pub fn exe(&self) -> Option<&PlannedFile> {
        self.exes.first()
    }

    /// Alle geplanten Dateien inklusive EXEs.
    pub fn all_configured_files(&self) -> Vec<&PlannedFile> {
        let mut result: Vec<&PlannedFile> = self.exes.iter().collect();
        result.extend(self.files.iter());
        result
    }

    /// Dateien, die in das ZIP-Archiv aufgenommen werden.
    pub fn zip_entries(&self) -> Vec<&PlannedFile> {
        self.all_configured_files()
            .into_iter()
            .filter(|file| file.is_in_zip())
            .collect()
    }

    /// Dateien, die einzeln auf GitHub hochgeladen werden.
    pub fn upload_files(&self) -> Vec<&PlannedFile> {
        self.all_configured_files()
            .into_iter()
            .filter(|file| file.is_uploaded_individually())
            .collect()
    }

    /// Erwartete Asset-Namen eines vollständigen GitHub-Releases.
    ///
    /// Enthält einzeln hochgeladene Dateien, das ZIP-Archiv und die
    /// Prüfsummendatei, sofern sie erzeugt wird.
    pub fn expected_asset_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        for file in self.upload_files() {
            push_unique(&mut names, file.upload_name());
        }
        if self.zip {
            push_unique(&mut names, file_name_of(&self.zip_name));
        }
        push_unique(&mut names, CHECKSUM_FILE.to_owned());
        names
    }
}

fn file_name_of(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_owned()
}

fn push_unique(names: &mut Vec<String>, name: String) {
    if !names
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(&name))
    {
        names.push(name);
    }
}

/// Normalisiert einen relativen Zielpfad für die Verwendung in ZIP und Release.
pub fn normalize_destination(value: &str) -> String {
    value
        .trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .to_owned()
}

/// Erstellt den Release-Plan aus Konfiguration und Projektdaten.
///
/// Die Konfiguration wird vollständig validiert. "Nicht veröffentlicht"-
/// Dateien werden nicht in den Plan aufgenommen.
pub fn plan_release(
    config: &ProjectConfig,
    project_dir: &Path,
    exe_path: &Path,
    bin_name: &str,
    version: &str,
    target: &str,
) -> Result<ReleasePlan> {
    plan_release_with_bins(
        config,
        project_dir,
        &[(bin_name.to_owned(), exe_path.to_path_buf())],
        version,
        target,
    )
}

/// Wie [`plan_release`], aber für mehrere erzeugte Binaries desselben Pakets.
///
/// Jede EXE erhält den Dateinamen `<binary>.exe` und denselben konfigurierten
/// `release.exe_mode`. Doppelte Ziele oder Kollisionen mit konfigurierten
/// Dateien werden abgelehnt.
pub fn plan_release_with_bins(
    config: &ProjectConfig,
    project_dir: &Path,
    binaries: &[(String, PathBuf)],
    version: &str,
    target: &str,
) -> Result<ReleasePlan> {
    let issues = config.validate(project_dir);
    if !issues.is_empty() {
        return Err(CoreError::Validation(format!(
            "Projektkonfiguration ist unvollständig: {}",
            issues.join("; ")
        )));
    }
    let project = config.project.name.trim().to_owned();
    let zip_enabled = config.release.zip;
    let mut destinations: HashSet<String> = HashSet::new();
    let mut exes = Vec::new();
    if let Some(exe_mode) = config.release.exe_mode.effective(zip_enabled) {
        for (bin_name, exe_path) in binaries {
            let bin_name = bin_name.trim();
            if bin_name.is_empty() {
                return Err(CoreError::Validation(
                    "Build-Ziel ohne Namen kann nicht ins Release aufgenommen werden".to_owned(),
                ));
            }
            let exe_name = format!("{bin_name}.exe");
            if !destinations.insert(exe_name.to_lowercase()) {
                return Err(CoreError::Validation(format!(
                    "Doppelter Dateiname im Release: {exe_name}"
                )));
            }
            exes.push(PlannedFile {
                source: exe_path.clone(),
                destination: exe_name,
                mode: exe_mode,
                origin: FileOrigin::Executable,
            });
        }
    }

    let mut files = Vec::new();
    for (index, file) in config.release.files.iter().enumerate() {
        let Some(effective_mode) = file.mode.effective(zip_enabled) else {
            continue;
        };
        let source_text = file.source.trim();
        let destination_template = if file.destination.trim().is_empty() {
            source_text
        } else {
            file.destination.trim()
        };
        let destination = normalize_destination(&render_template(
            destination_template,
            &project,
            version,
            target,
        ));
        if !is_safe_relative_path(&destination) {
            return Err(CoreError::Validation(format!(
                "release.files[{}]: ungültiger Zielpfad '{}'",
                index + 1,
                destination
            )));
        }
        if !destinations.insert(destination.to_lowercase()) {
            return Err(CoreError::Validation(format!(
                "Doppelter Dateiname im Release: {destination}"
            )));
        }
        let source = project_dir.join(source_text);
        if !source.is_file() {
            return Err(CoreError::Filesystem(format!(
                "Release-Quelldatei '{}' existiert nicht",
                source.display()
            )));
        }
        files.push(PlannedFile {
            source,
            destination,
            mode: effective_mode,
            origin: FileOrigin::Configured,
        });
    }

    let zip_name = if config.release.zip {
        let rendered = normalize_destination(&config.render_zip_name(&project, version, target));
        if !is_safe_relative_path(&rendered) || rendered.contains('/') {
            return Err(CoreError::Validation(format!(
                "Ungültiger ZIP-Dateiname: '{rendered}'"
            )));
        }
        if !destinations.insert(rendered.to_lowercase()) {
            return Err(CoreError::Validation(format!(
                "ZIP-Dateiname kollidiert mit einer Release-Datei: {rendered}"
            )));
        }
        rendered
    } else {
        String::new()
    };

    let plan = ReleasePlan {
        project,
        version: version.to_owned(),
        target: target.to_owned(),
        exes,
        files,
        zip: config.release.zip,
        zip_name,
    };
    if plan.zip && plan.zip_entries().is_empty() {
        return Err(CoreError::Validation(
            "ZIP-Archiv ist aktiviert, aber keine Datei ist für das ZIP ausgewählt".to_owned(),
        ));
    }
    Ok(plan)
}

/// Erstellt das ZIP-Archiv eines Release-Plans im Release-Verzeichnis.
pub fn create_release_zip(plan: &ReleasePlan, release_dir: &Path) -> Result<Option<PathBuf>> {
    if !plan.zip {
        return Ok(None);
    }
    let entries = plan
        .zip_entries()
        .into_iter()
        .map(|file| ZipEntry::new(&file.source, file.destination.clone()))
        .collect::<Vec<_>>();
    if entries.is_empty() {
        return Err(CoreError::Validation(
            "ZIP-Archiv benötigt mindestens eine Datei".to_owned(),
        ));
    }
    let zip_path = release_dir.join(&plan.zip_name);
    create_zip(&zip_path, &entries, false)?;
    Ok(Some(zip_path))
}

/// Berechnet die SHA-256-Prüfsumme einer Datei als Kleinbuchstaben-Hex.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path).map_err(|error| {
        CoreError::Filesystem(format!(
            "Datei '{}' kann für die Prüfsumme nicht geöffnet werden: {error}",
            path.display()
        ))
    })?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|error| {
            CoreError::Filesystem(format!(
                "Datei '{}' kann für die Prüfsumme nicht gelesen werden: {error}",
                path.display()
            ))
        })?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Berechnet die SHA-256-Prüfsumme für einen Byte-Puffer.
pub fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Ein Eintrag der Prüfsummendatei.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecksumEntry {
    /// Relativer Pfad mit `/` als Trenner.
    pub relative_path: String,
    pub sha256: String,
    pub size: u64,
}

/// Schreibt `SHA256SUMS.txt` in das Release-Verzeichnis.
///
/// Die Einträge werden nach Pfad sortiert. Die Datei selbst ist nicht
/// Bestandteil der Einträge. Liefert Pfad, Inhalt und Prüfsumme der Datei.
pub fn write_checksums(
    release_dir: &Path,
    entries: &[ChecksumEntry],
) -> Result<(PathBuf, String, ChecksumEntry)> {
    let mut sorted = entries.to_vec();
    sorted.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    let mut content = String::new();
    for entry in &sorted {
        content.push_str(&format!("{}  {}\n", entry.sha256, entry.relative_path));
    }
    let path = release_dir.join(CHECKSUM_FILE);
    rust_core_filesystem::safe_ops::safe_write(&path.to_string_lossy(), &content)?;
    let sha256 = sha256_bytes(content.as_bytes());
    let size = content.len() as u64;
    Ok((
        path.clone(),
        content,
        ChecksumEntry {
            relative_path: CHECKSUM_FILE.to_owned(),
            sha256,
            size,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ProjectConfig, ReleaseFile};

    fn setup_project() -> (tempfile::TempDir, ProjectConfig) {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        std::fs::write(root.join("README.md"), "readme").unwrap();
        std::fs::write(root.join("LICENSE"), "license").unwrap();
        std::fs::write(root.join("CHANGELOG.md"), "changelog").unwrap();
        std::fs::write(root.join("intern.txt"), "intern").unwrap();
        std::fs::create_dir_all(root.join("assets")).unwrap();
        std::fs::write(root.join("assets/app.ico"), [0u8, 1, 2]).unwrap();
        let mut config = ProjectConfig::starter(root, "demo", "demo");
        config.project.name = "Demo".to_owned();
        config.windows.file_description = "Demo".to_owned();
        config.windows.company_name = "Firma".to_owned();
        config.windows.copyright = "Copyright".to_owned();
        config.release.zip = true;
        config.release.zip_name = "{project}-{version}-{target}-{architecture}.zip".to_owned();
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
            ReleaseFile {
                source: "CHANGELOG.md".to_owned(),
                destination: "CHANGELOG.md".to_owned(),
                mode: FileMode::Upload,
            },
            ReleaseFile {
                source: "intern.txt".to_owned(),
                destination: "intern.txt".to_owned(),
                mode: FileMode::None,
            },
        ];
        (directory, config)
    }

    #[test]
    fn plans_files_according_to_modes() {
        let (directory, config) = setup_project();
        let root = directory.path();
        let plan = plan_release(
            &config,
            root,
            Path::new("C:/target/demo.exe"),
            "demo",
            "1.2.0",
            "x86_64-pc-windows-msvc",
        )
        .unwrap();
        assert_eq!(plan.zip_name, "Demo-1.2.0-x86_64-pc-windows-msvc-x64.zip");
        let files = plan.all_configured_files();
        assert_eq!(files.len(), 4, "Datei mit Modus 'none' wird nicht geplant");
        assert!(files.iter().all(|file| file.destination != "intern.txt"));
        let zip_entries = plan
            .zip_entries()
            .into_iter()
            .map(|file| file.destination.as_str())
            .collect::<Vec<_>>();
        assert_eq!(zip_entries, vec!["demo.exe", "README.md", "LICENSE"]);
        let uploads = plan
            .upload_files()
            .into_iter()
            .map(|file| file.upload_name())
            .collect::<Vec<_>>();
        assert_eq!(uploads, vec!["demo.exe", "LICENSE", "CHANGELOG.md"]);
        let expected = plan.expected_asset_names();
        assert!(expected.contains(&"demo.exe".to_owned()));
        assert!(expected.contains(&"LICENSE".to_owned()));
        assert!(expected.contains(&"CHANGELOG.md".to_owned()));
        assert!(expected.contains(&plan.zip_name));
        assert!(expected.contains(&CHECKSUM_FILE.to_owned()));
        assert!(!expected.contains(&"README.md".to_owned()));
    }

    #[test]
    fn zip_disabled_ignores_zip_only_files_and_treats_both_as_upload() {
        let (directory, mut config) = setup_project();
        let root = directory.path();
        config.release.zip = false;
        // Reine ZIP-Datei darf ohne ZIP weder validiert noch übernommen werden.
        std::fs::remove_file(root.join("README.md")).unwrap();
        let exe = root.join("demo.exe");
        let plan = plan_release(
            &config,
            root,
            &exe,
            "demo",
            "1.2.0",
            "x86_64-pc-windows-msvc",
        )
        .unwrap();
        assert!(!plan.zip);
        assert!(plan.zip_name.is_empty());
        let destinations = plan
            .all_configured_files()
            .into_iter()
            .map(|file| file.destination.as_str())
            .collect::<Vec<_>>();
        assert_eq!(destinations, vec!["demo.exe", "LICENSE", "CHANGELOG.md"]);
        let exe_file = plan.exe().unwrap();
        assert_eq!(exe_file.mode, FileMode::Upload);
        assert!(exe_file.is_uploaded_individually());
        assert!(!exe_file.is_in_zip());
        let license = plan
            .files
            .iter()
            .find(|file| file.destination == "LICENSE")
            .unwrap();
        assert_eq!(license.mode, FileMode::Upload);
        assert!(plan.zip_entries().is_empty());
        let uploads = plan
            .upload_files()
            .into_iter()
            .map(|file| file.upload_name())
            .collect::<Vec<_>>();
        assert_eq!(uploads, vec!["demo.exe", "LICENSE", "CHANGELOG.md"]);
        assert_eq!(
            plan.expected_asset_names(),
            vec!["demo.exe", "LICENSE", "CHANGELOG.md", CHECKSUM_FILE]
        );
        let release_dir = root.join("release");
        std::fs::create_dir_all(&release_dir).unwrap();
        assert!(create_release_zip(&plan, &release_dir).unwrap().is_none());

        // Auch der EXE-Modus "Nur im ZIP" entfällt ohne ZIP.
        config.release.exe_mode = FileMode::Zip;
        let plan = plan_release(
            &config,
            root,
            &exe,
            "demo",
            "1.2.0",
            "x86_64-pc-windows-msvc",
        )
        .unwrap();
        assert!(plan.exe().is_none());
        assert!(plan.exes.is_empty());
    }

    #[test]
    fn plans_multiple_executables_and_rejects_collisions() {
        let (directory, mut config) = setup_project();
        let root = directory.path();
        config.release.zip = false;
        config.release.exe_mode = FileMode::Upload;
        let binaries = vec![
            ("demo".to_owned(), root.join("demo.exe")),
            ("demo-cli".to_owned(), root.join("demo-cli.exe")),
        ];
        let plan =
            plan_release_with_bins(&config, root, &binaries, "1.2.0", "x86_64-pc-windows-msvc")
                .unwrap();
        let destinations: Vec<&str> = plan
            .all_configured_files()
            .into_iter()
            .map(|file| file.destination.as_str())
            .collect();
        assert_eq!(
            destinations,
            vec!["demo.exe", "demo-cli.exe", "LICENSE", "CHANGELOG.md"]
        );
        assert!(plan.zip_entries().is_empty());
        let uploads: Vec<String> = plan
            .upload_files()
            .into_iter()
            .map(|file| file.upload_name())
            .collect();
        assert_eq!(
            uploads,
            vec!["demo.exe", "demo-cli.exe", "LICENSE", "CHANGELOG.md"]
        );
        assert_eq!(
            plan.expected_asset_names(),
            vec![
                "demo.exe",
                "demo-cli.exe",
                "LICENSE",
                "CHANGELOG.md",
                CHECKSUM_FILE
            ]
        );

        // Zwei Ziele mit gleichem EXE-Namen sind ein Fehler.
        let duplicate = vec![
            ("demo".to_owned(), root.join("demo.exe")),
            ("demo".to_owned(), root.join("other.exe")),
        ];
        let error =
            plan_release_with_bins(&config, root, &duplicate, "1.2.0", "x86_64-pc-windows-msvc")
                .unwrap_err();
        assert!(error.to_string().contains("demo.exe"));
    }

    #[test]
    fn renders_placeholders_in_destination() {
        let (directory, mut config) = setup_project();
        let root = directory.path();
        config.release.files[0].destination = "docs/{project}-{version}.md".to_owned();
        let plan = plan_release(
            &config,
            root,
            Path::new("C:/target/demo.exe"),
            "demo",
            "1.2.0",
            "x86_64-pc-windows-msvc",
        )
        .unwrap();
        let readme = plan
            .files
            .iter()
            .find(|file| file.source.ends_with("README.md"))
            .unwrap();
        assert_eq!(readme.destination, "docs/Demo-1.2.0.md");
    }

    #[test]
    fn rejects_missing_configured_file() {
        let (directory, config) = setup_project();
        std::fs::remove_file(directory.path().join("LICENSE")).unwrap();
        let error = plan_release(
            &config,
            directory.path(),
            Path::new("C:/target/demo.exe"),
            "demo",
            "1.2.0",
            "x86_64-pc-windows-msvc",
        )
        .unwrap_err();
        assert!(error.to_string().contains("LICENSE"));

        let (directory, mut config2) = setup_project();
        config2.release.files[0].source = "../escape.txt".to_owned();
        let error = plan_release(
            &config2,
            directory.path(),
            Path::new("C:/target/demo.exe"),
            "demo",
            "1.2.0",
            "x86_64-pc-windows-msvc",
        )
        .unwrap_err();
        assert!(error.to_string().contains("release.files"));
    }

    #[test]
    fn rejects_zip_without_entries_and_duplicate_destinations() {
        let (directory, mut config) = setup_project();
        let root = directory.path();
        for file in &mut config.release.files {
            file.mode = FileMode::Upload;
        }
        config.release.exe_mode = FileMode::Upload;
        let error = plan_release(
            &config,
            root,
            Path::new("C:/target/demo.exe"),
            "demo",
            "1.2.0",
            "x86_64-pc-windows-msvc",
        )
        .unwrap_err();
        assert!(error.to_string().contains("ZIP"));

        let (directory2, mut config2) = setup_project();
        config2.release.files[1].destination = "README.md".to_owned();
        let error = plan_release(
            &config2,
            directory2.path(),
            Path::new("C:/target/demo.exe"),
            "demo",
            "1.2.0",
            "x86_64-pc-windows-msvc",
        )
        .unwrap_err();
        assert!(error.to_string().contains("Doppelter"));
    }

    #[test]
    fn computes_sha256_of_known_content() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("hello.txt");
        std::fs::write(&file, b"hello world").unwrap();
        assert_eq!(
            sha256_file(&file).unwrap(),
            "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9"
        );
        assert_eq!(sha256_bytes(b"hello world"), sha256_file(&file).unwrap());
    }

    #[test]
    fn creates_zip_from_release_plan() {
        let (directory, config) = setup_project();
        let root = directory.path();
        let exe = root.join("demo.exe");
        std::fs::write(&exe, b"exe-bytes").unwrap();
        let plan = plan_release(
            &config,
            root,
            &exe,
            "demo",
            "1.2.0",
            "x86_64-pc-windows-msvc",
        )
        .unwrap();
        let release_dir = root.join("release");
        std::fs::create_dir_all(&release_dir).unwrap();
        let zip_path = create_release_zip(&plan, &release_dir).unwrap().unwrap();
        assert_eq!(
            zip_path.file_name().unwrap().to_string_lossy(),
            plan.zip_name
        );
        let mut names = rust_core_archive::list_zip_names(&zip_path).unwrap();
        names.sort();
        assert_eq!(names, vec!["LICENSE", "README.md", "demo.exe"]);
        // Ein zweites Archiv ohne Überschreiben schlägt fehl.
        assert!(create_release_zip(&plan, &release_dir).is_err());
    }

    #[test]
    fn writes_sorted_checksum_file() {
        let directory = tempfile::tempdir().unwrap();
        let entries = vec![
            ChecksumEntry {
                relative_path: "z.txt".to_owned(),
                sha256: "bb".to_owned(),
                size: 1,
            },
            ChecksumEntry {
                relative_path: "a.txt".to_owned(),
                sha256: "aa".to_owned(),
                size: 2,
            },
        ];
        let (path, content, own) = write_checksums(directory.path(), &entries).unwrap();
        assert_eq!(content, "aa  a.txt\nbb  z.txt\n");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), content);
        assert_eq!(own.sha256, sha256_bytes(content.as_bytes()));
        assert_eq!(own.size, content.len() as u64);
    }
}
