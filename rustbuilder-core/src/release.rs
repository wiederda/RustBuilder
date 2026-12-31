//! Ablauf eines Release-Builds: Konfiguration, Ressourcen, Cargo-Build,
//! Release-Verzeichnis, Dateien, ZIP, Prüfsummen und Release-Übersicht.

use crate::archive::{
    CHECKSUM_FILE, ChecksumEntry, FileOrigin, PlannedFile, ReleasePlan, create_release_zip,
    plan_release_with_bins, sha256_file, write_checksums,
};
use crate::build::{
    BuildLine, CargoBuildRequest, prepare_windows_resources_named, run_cargo_build,
};
use crate::config::{AppSettings, ProjectConfig};
use crate::project::{host_target, load_cargo_metadata, read_cargo_version, select_build_targets};
use crate::version::{parse_version, windows_version};
use rust_core_error::{CoreError, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// Empfänger von Fortschritt und Protokollzeilen aus der Fachlogik.
pub trait ReleaseObserver {
    fn on_progress(&mut self, percent: u8, stage: &str);
    fn on_log(&mut self, level: &str, message: &str);
}

/// Beobachter, der alle Meldungen ignoriert.
#[derive(Debug, Default)]
pub struct NoopObserver;

impl ReleaseObserver for NoopObserver {
    fn on_progress(&mut self, _percent: u8, _stage: &str) {}
    fn on_log(&mut self, _level: &str, _message: &str) {}
}

/// Optionen für den Release-Build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReleaseOptions {
    /// Bestehendes, nicht leeres Release-Verzeichnis ausdrücklich überschreiben.
    pub overwrite_existing_dir: bool,
}

/// Eine fertiggestellte Datei im Release-Verzeichnis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleasedFile {
    /// Relativer Pfad im Release-Verzeichnis (mit `/`).
    pub relative_path: String,
    /// Absoluter Pfad im Release-Verzeichnis.
    pub absolute_path: PathBuf,
    pub size: u64,
    /// SHA-256-Prüfsumme (Kleinbuchstaben-Hex).
    pub sha256: String,
    pub origin: FileOrigin,
    /// Name als GitHub-Release-Asset, sofern die Datei hochgeladen wird.
    pub upload_name: Option<String>,
    /// Enthält das ZIP-Archiv diese Datei?
    pub in_zip: bool,
}

/// Ergebnis eines erfolgreichen Release-Builds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseResult {
    pub project: String,
    pub version: String,
    pub windows_version: String,
    pub target: String,
    pub release_dir: PathBuf,
    /// Pfad der ersten erzeugten EXE (bei einem Binary die einzige).
    pub exe_path: PathBuf,
    /// Pfade aller erzeugten EXEs in Build-Reihenfolge.
    pub exe_paths: Vec<PathBuf>,
    pub zip_path: Option<PathBuf>,
    pub checksums_path: PathBuf,
    pub zip_name: Option<String>,
    pub files: Vec<ReleasedFile>,
    pub started_at: String,
    pub finished_at: String,
}

impl ReleaseResult {
    /// Dateien, die auf GitHub hochgeladen werden sollen.
    pub fn upload_files(&self) -> Vec<&ReleasedFile> {
        self.files
            .iter()
            .filter(|file| file.upload_name.is_some())
            .collect()
    }

    /// Datei anhand ihres Asset-Namens suchen.
    pub fn find_upload(&self, asset_name: &str) -> Option<&ReleasedFile> {
        self.files.iter().find(|file| {
            file.upload_name
                .as_deref()
                .is_some_and(|name| name == asset_name)
        })
    }
}

/// Gemeinsames Release-Verzeichnis: `<release_root>/<project>/<version>`.
pub fn release_dir(release_root: &Path, project: &str, version: &str) -> Result<PathBuf> {
    let project = project.trim();
    let version = version.trim();
    if release_root.as_os_str().is_empty() {
        return Err(CoreError::Validation(
            "Release-Verzeichnis (release_root) ist nicht konfiguriert".to_owned(),
        ));
    }
    if project.is_empty()
        || project.contains('/')
        || project.contains('\\')
        || project.contains("..")
    {
        return Err(CoreError::Validation(format!(
            "Ungültiger Projektname für das Release-Verzeichnis: '{project}'"
        )));
    }
    if version.is_empty()
        || version.contains('/')
        || version.contains('\\')
        || version.contains("..")
    {
        return Err(CoreError::Validation(format!(
            "Ungültige Version für das Release-Verzeichnis: '{version}'"
        )));
    }
    Ok(release_root.join(project).join(version))
}

/// Ergebnis der Verzeichnisvorbereitung.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectoryState {
    Created,
    ReusedEmpty,
    ReplacedExisting,
}

/// Prüft und erstellt das Release-Verzeichnis.
///
/// Ein bestehendes, nicht leeres Verzeichnis wird nur mit
/// `overwrite = true` ersetzt. Ein bestehendes leeres Verzeichnis wird
/// wiederverwendet. Das Verzeichnis wird vor der Prüfung nicht verändert.
pub fn prepare_release_directory(directory: &Path, overwrite: bool) -> Result<DirectoryState> {
    if directory.exists() {
        if !directory.is_dir() {
            return Err(CoreError::Filesystem(format!(
                "Release-Pfad '{}' existiert bereits als Datei",
                directory.display()
            )));
        }
        let has_entries = std::fs::read_dir(directory)
            .map_err(|error| {
                CoreError::Filesystem(format!(
                    "Release-Verzeichnis '{}' kann nicht gelesen werden: {error}",
                    directory.display()
                ))
            })?
            .next()
            .is_some();
        if !has_entries {
            return Ok(DirectoryState::ReusedEmpty);
        }
        if !overwrite {
            return Err(CoreError::Validation(format!(
                "Release-Verzeichnis '{}' existiert bereits und enthält Dateien. \
                 Überschreiben wurde nicht bestätigt.",
                directory.display()
            )));
        }
        std::fs::remove_dir_all(directory).map_err(|error| {
            CoreError::Filesystem(format!(
                "Bestehendes Release-Verzeichnis '{}' kann nicht ersetzt werden: {error}",
                directory.display()
            ))
        })?;
        std::fs::create_dir_all(directory).map_err(|error| {
            CoreError::Filesystem(format!(
                "Release-Verzeichnis '{}' kann nicht erstellt werden: {error}",
                directory.display()
            ))
        })?;
        return Ok(DirectoryState::ReplacedExisting);
    }
    std::fs::create_dir_all(directory).map_err(|error| {
        CoreError::Filesystem(format!(
            "Release-Verzeichnis '{}' kann nicht erstellt werden: {error}",
            directory.display()
        ))
    })?;
    Ok(DirectoryState::Created)
}

/// Kopiert die geplanten Dateien in das Release-Verzeichnis.
pub fn copy_planned_files(plan: &ReleasePlan, release_dir: &Path) -> Result<Vec<ReleasedFile>> {
    let mut copied = Vec::new();
    for file in plan.all_configured_files() {
        let target = release_dir.join(&file.destination);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                CoreError::Filesystem(format!(
                    "Zielverzeichnis '{}' kann nicht erstellt werden: {error}",
                    parent.display()
                ))
            })?;
        }
        let size = std::fs::metadata(&file.source)
            .map_err(|error| {
                CoreError::Filesystem(format!(
                    "Quelldatei '{}' kann nicht gelesen werden: {error}",
                    file.source.display()
                ))
            })?
            .len();
        std::fs::copy(&file.source, &target).map_err(|error| {
            CoreError::Filesystem(format!(
                "Datei '{}' kann nicht nach '{}' kopiert werden: {error}",
                file.source.display(),
                target.display()
            ))
        })?;
        let sha256 = sha256_file(&target)?;
        copied.push(ReleasedFile {
            relative_path: file.destination.clone(),
            absolute_path: target,
            size,
            sha256,
            origin: file.origin,
            upload_name: file.is_uploaded_individually().then(|| file.upload_name()),
            in_zip: file.is_in_zip(),
        });
    }
    Ok(copied)
}

/// Schreibt Prüfsummen für alle Dateien im Release-Verzeichnis.
pub fn collect_and_write_checksums(
    release_dir: &Path,
    files: &[ReleasedFile],
) -> Result<(Vec<ReleasedFile>, Vec<ChecksumEntry>)> {
    let mut entries: Vec<ChecksumEntry> = files
        .iter()
        .map(|file| ChecksumEntry {
            relative_path: file.relative_path.clone(),
            sha256: file.sha256.clone(),
            size: file.size,
        })
        .collect();
    let (checksum_path, _content, own) = write_checksums(release_dir, &entries)?;
    let checksum_file = ReleasedFile {
        relative_path: CHECKSUM_FILE.to_owned(),
        absolute_path: checksum_path,
        size: own.size,
        sha256: own.sha256.clone(),
        origin: FileOrigin::Checksum,
        upload_name: Some(CHECKSUM_FILE.to_owned()),
        in_zip: false,
    };
    entries.push(own);
    let mut all = files.to_vec();
    all.push(checksum_file);
    Ok((all, entries))
}

fn emit(observer: &mut dyn ReleaseObserver, level: &str, message: &str) {
    observer.on_log(level, message);
    match level {
        "ERROR" => rust_core_logging::levels::error(message),
        "WARN" => rust_core_logging::levels::warn(message),
        "DEBUG" => rust_core_logging::levels::debug(message),
        _ => rust_core_logging::levels::info(message),
    }
}

fn progress(observer: &mut dyn ReleaseObserver, percent: u8, stage: &str) {
    observer.on_progress(percent, stage);
}

/// Führt den vollständigen Release-Build aus.
///
/// Der Aufruf blockiert und sollte aus einem Hintergrund-Thread erfolgen.
/// Über `cancel` kann der Cargo-Build abgebrochen werden. Alle Schritte werden
/// über den Rust-Core protokolliert und zusätzlich an `observer` gemeldet.
pub fn run_release(
    project_dir: &Path,
    settings: &AppSettings,
    options: ReleaseOptions,
    cancel: &AtomicBool,
    observer: &mut dyn ReleaseObserver,
) -> Result<ReleaseResult> {
    let result = run_release_inner(project_dir, settings, options, cancel, observer);
    if let Err(error) = &result {
        emit(
            observer,
            "ERROR",
            &format!("Release fehlgeschlagen: {error}"),
        );
    }
    result
}

fn run_release_inner(
    project_dir: &Path,
    settings: &AppSettings,
    options: ReleaseOptions,
    cancel: &AtomicBool,
    observer: &mut dyn ReleaseObserver,
) -> Result<ReleaseResult> {
    let started_at = rust_core_logging::timestamps::now_iso();
    emit(
        observer,
        "INFO",
        &format!(
            "Release-Build gestartet für Projekt '{}'",
            project_dir.display()
        ),
    );

    // 1. Projektkonfiguration einlesen.
    progress(observer, 2, "Projektkonfiguration einlesen");
    let config = ProjectConfig::load_from_project(project_dir).map_err(|error| {
        CoreError::Config(format!(
            "Projektkonfiguration '{}' kann nicht gelesen werden: {error}",
            ProjectConfig::config_path(project_dir).display()
        ))
    })?;

    // 2. Cargo-Version und Paket-/Bin-Auswahl ermitteln.
    progress(observer, 6, "Cargo-Projekt und Version ermitteln");
    let metadata = load_cargo_metadata(project_dir)?;
    let targets = select_build_targets(&metadata, &config.build, &config.project.name)?;
    let package_name = targets
        .first()
        .map(|target| target.package.clone())
        .ok_or_else(|| CoreError::Validation("Kein Build-Ziel ausgewählt".to_owned()))?;
    let package = metadata
        .packages
        .iter()
        .find(|package| package.name == package_name)
        .ok_or_else(|| {
            CoreError::Validation(format!("Cargo-Paket '{package_name}' wurde nicht gefunden"))
        })?
        .clone();
    let version_source = if package.manifest_path.is_empty() {
        project_dir.join("Cargo.toml")
    } else {
        PathBuf::from(&package.manifest_path)
    };
    let version_text =
        read_cargo_version(&version_source).or_else(|_| read_cargo_version(project_dir))?;
    let version = parse_version(&version_text)?;
    let version_text = version.to_string();
    let windows_version_text = windows_version(&version);
    let target_summary: Vec<String> = targets
        .iter()
        .map(|target| {
            if target.package == package.name {
                target.bin.clone()
            } else {
                format!("{}/{}", target.package, target.bin)
            }
        })
        .collect();
    emit(
        observer,
        "INFO",
        &format!(
            "Projekt '{}': Cargo-Version {version_text}, Windows-Version {windows_version_text}, \
             Paket(e) '{}', Binärziel(e) '{}'",
            config.project.name,
            package.name,
            target_summary.join(", ")
        ),
    );

    // 3. Konfiguration validieren.
    progress(observer, 10, "Konfiguration validieren");
    let issues = config.validate(project_dir);
    if !issues.is_empty() {
        return Err(CoreError::Validation(format!(
            "Projektkonfiguration ist unvollständig oder ungültig: {}",
            issues.join("; ")
        )));
    }
    for hint in config.windows_hints(project_dir) {
        emit(
            observer,
            "WARN",
            &format!("Hinweis (nicht blockierend): {hint}"),
        );
    }
    let target = if config.build.target.trim().is_empty() {
        host_target()
    } else {
        config.build.target.trim().to_owned()
    };

    // 4./5. Windows-Ressourcen vorbereiten und Cargo-Release-Build(s) starten.
    //
    // Alle Binaries eines Releases teilen sich denselben `.res`-Pfad (benannt
    // nach dem primären Paket). Vor jedem Build wird die `.res` mit den
    // Ressourcen genau dieses Binaries neu erzeugt. Dadurch bleiben die
    // Rustflags für alle Binaries identisch und Cargo muss gemeinsame
    // Abhängigkeiten nur einmal übersetzen – auch bei Zielen aus mehreren
    // Workspace-Paketen.
    let binary_count = targets.len().max(1) as u16;
    let mut built_binaries: Vec<(String, PathBuf)> = Vec::new();
    let mut build_logged = 0usize;
    for (index, build_target) in targets.iter().enumerate() {
        let bin_name = &build_target.bin;
        let index = index as u16;
        let resource_percent = 15 + (index * 40 / binary_count) as u8;
        let build_percent = 15 + (((index * 2 + 1) * 40) / (2 * binary_count)) as u8;
        let request = CargoBuildRequest {
            project_dir: project_dir.to_path_buf(),
            manifest_path: project_dir.join("Cargo.toml"),
            target_directory: PathBuf::from(&metadata.target_directory),
            package: build_target.package.clone(),
            bin: bin_name.clone(),
            target: target.clone(),
        };
        progress(
            observer,
            resource_percent,
            &format!("Windows-Ressourcen vorbereiten: {bin_name}"),
        );
        let resource = prepare_windows_resources_named(
            &request,
            &config.windows,
            &version_text,
            &package.name,
        )?;
        if let Some(resource) = &resource {
            emit(
                observer,
                "INFO",
                &format!(
                    "Windows-Ressourcen für '{bin_name}' kompiliert: {}",
                    resource.display()
                ),
            );
        } else {
            emit(
                observer,
                "WARN",
                "Windows-Ressourcen werden auf diesem Host nicht eingebettet",
            );
        }

        progress(
            observer,
            build_percent,
            &format!("Cargo-Release-Build starten: {bin_name}"),
        );
        let mut on_output = |line: BuildLine| {
            build_logged += 1;
            let level = if line.is_stderr { "WARN" } else { "INFO" };
            emit(observer, level, &format!("[cargo] {}", line.text));
        };
        let build_result = run_cargo_build(&request, resource.as_deref(), cancel, &mut on_output);
        if let Err(error) = build_result {
            return Err(CoreError::Process(format!(
                "{error}. Siehe Cargo-Ausgabe im Protokoll ({build_logged} Zeilen)."
            )));
        }
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(CoreError::Process(
                "Release wurde durch den Benutzer abgebrochen".to_owned(),
            ));
        }
        let binary_path = request.binary_path();
        if !binary_path.is_file() {
            return Err(CoreError::Filesystem(format!(
                "Erwartete Release-Datei '{}' wurde nach dem Build nicht gefunden",
                binary_path.display()
            )));
        }
        emit(
            observer,
            "INFO",
            &format!(
                "Cargo-Release-Build abgeschlossen: {} ({} Ausgabezeilen insgesamt)",
                binary_path.display(),
                build_logged
            ),
        );
        built_binaries.push((bin_name.clone(), binary_path));
    }
    let binary_path = built_binaries
        .first()
        .map(|(_, path)| path.clone())
        .unwrap_or_default();

    // 6/7. Dateiauswahl prüfen und Release-Verzeichnis vorbereiten.
    progress(
        observer,
        58,
        "Dateien auswählen und Release-Verzeichnis prüfen",
    );
    let plan = plan_release_with_bins(
        &config,
        project_dir,
        &built_binaries,
        &version_text,
        &target,
    )?;
    let release_root = PathBuf::from(settings.release_root.trim());
    let release_dir = release_dir(&release_root, &plan.project, &version_text)?;

    progress(observer, 62, "Release-Verzeichnis erstellen");
    let state = prepare_release_directory(&release_dir, options.overwrite_existing_dir)?;
    match state {
        DirectoryState::Created => emit(
            observer,
            "INFO",
            &format!("Release-Verzeichnis erstellt: {}", release_dir.display()),
        ),
        DirectoryState::ReusedEmpty => emit(
            observer,
            "INFO",
            &format!(
                "Leeres Release-Verzeichnis wird verwendet: {}",
                release_dir.display()
            ),
        ),
        DirectoryState::ReplacedExisting => emit(
            observer,
            "WARN",
            &format!(
                "Bestehendes Release-Verzeichnis wurde überschrieben: {}",
                release_dir.display()
            ),
        ),
    }

    // 8. Ausgewählte Dateien bereitstellen.
    progress(observer, 68, "Release-Dateien übernehmen");
    let copied = copy_planned_files(&plan, &release_dir)?;
    for file in &copied {
        emit(
            observer,
            "INFO",
            &format!(
                "Datei übernommen: {} -> {} ({} Bytes, SHA-256 {})",
                file.origin_label(),
                file.absolute_path.display(),
                file.size,
                file.sha256
            ),
        );
    }

    // 9. ZIP-Archiv erstellen.
    progress(observer, 78, "ZIP-Archiv erstellen");
    let zip_path = create_release_zip(&plan, &release_dir)?;
    let mut files = copied;
    if let Some(zip_path) = &zip_path {
        let sha256 = sha256_file(zip_path)?;
        let size = std::fs::metadata(zip_path)
            .map_err(|error| {
                CoreError::Filesystem(format!(
                    "ZIP-Archiv '{}' kann nicht gelesen werden: {error}",
                    zip_path.display()
                ))
            })?
            .len();
        let zip_name = plan.zip_name.clone();
        emit(
            observer,
            "INFO",
            &format!(
                "ZIP-Archiv erstellt: {} ({} Bytes, SHA-256 {})",
                zip_path.display(),
                size,
                sha256
            ),
        );
        files.push(ReleasedFile {
            relative_path: zip_name.clone(),
            absolute_path: zip_path.clone(),
            size,
            sha256,
            origin: FileOrigin::ZipArchive,
            upload_name: Some(zip_name),
            in_zip: false,
        });
    }

    // 10. SHA-256-Prüfsummen erzeugen.
    progress(observer, 90, "SHA-256-Prüfsummen erzeugen");
    let (files, entries) = collect_and_write_checksums(&release_dir, &files)?;
    let checksum_path = release_dir.join(CHECKSUM_FILE);
    emit(
        observer,
        "INFO",
        &format!(
            "Prüfsummendatei erstellt: {} ({} Einträge)",
            checksum_path.display(),
            entries.len()
        ),
    );

    progress(observer, 100, "Release abgeschlossen");
    let finished_at = rust_core_logging::timestamps::now_iso();
    let result = ReleaseResult {
        project: plan.project.clone(),
        version: version_text,
        windows_version: windows_version_text,
        target,
        release_dir,
        exe_path: binary_path,
        exe_paths: built_binaries.into_iter().map(|(_, path)| path).collect(),
        zip_path,
        checksums_path: checksum_path,
        zip_name: plan.zip.then(|| plan.zip_name.clone()),
        files,
        started_at,
        finished_at,
    };
    emit(
        observer,
        "INFO",
        &format!(
            "Release-Build erfolgreich: {} v{} in {} ({} Dateien)",
            result.project,
            result.version,
            result.release_dir.display(),
            result.files.len()
        ),
    );
    Ok(result)
}

impl ReleasedFile {
    /// Verständliche Bezeichnung der Herkunft.
    pub fn origin_label(&self) -> &'static str {
        match self.origin {
            FileOrigin::Executable => "EXE",
            FileOrigin::Configured => "Datei",
            FileOrigin::ZipArchive => "ZIP",
            FileOrigin::Checksum => "Prüfsummen",
        }
    }
}

/// Lädt die erwarteten Upload-Namen eines Release-Plans für die Vorschau.
pub fn preview_upload_files(plan: &ReleasePlan) -> Vec<PreviewFile> {
    let mut files = Vec::new();
    for file in plan.all_configured_files() {
        files.push(PreviewFile::from_planned(file));
    }
    if plan.zip {
        files.push(PreviewFile {
            name: plan.zip_name.clone(),
            source: PathBuf::new(),
            size: None,
            action: PreviewAction::ZipUpload,
        });
    }
    files.push(PreviewFile {
        name: CHECKSUM_FILE.to_owned(),
        source: PathBuf::new(),
        size: None,
        action: PreviewAction::ChecksumUpload,
    });
    files
}

/// Datei in der Veröffentlichungsvorschau.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewFile {
    pub name: String,
    pub source: PathBuf,
    /// `None`, wenn die Datei erst während des Builds erzeugt wird.
    pub size: Option<u64>,
    pub action: PreviewAction,
}

/// Veröffentlichungsaktion einer Datei in der Vorschau.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewAction {
    /// Wird einzeln hochgeladen.
    Upload,
    /// Wird nur in das ZIP-Archiv aufgenommen.
    ZipOnly,
    /// Wird einzeln und im ZIP-Archiv veröffentlicht.
    UploadAndZip,
    /// Wird einzeln hochgeladen (erzeugtes ZIP-Archiv).
    ZipUpload,
    /// Wird als Prüfsummendatei hochgeladen.
    ChecksumUpload,
}

impl PreviewAction {
    pub fn label(self) -> &'static str {
        match self {
            PreviewAction::Upload => "Einzeln hochladen",
            PreviewAction::ZipOnly => "Nur im ZIP",
            PreviewAction::UploadAndZip => "Einzeln + ZIP",
            PreviewAction::ZipUpload => "ZIP-Archiv hochladen",
            PreviewAction::ChecksumUpload => "Prüfsummen hochladen",
        }
    }
}

impl PreviewFile {
    fn from_planned(file: &PlannedFile) -> Self {
        let action = match (file.is_uploaded_individually(), file.is_in_zip()) {
            (true, true) => PreviewAction::UploadAndZip,
            (true, false) => PreviewAction::Upload,
            (false, true) => PreviewAction::ZipOnly,
            (false, false) => PreviewAction::ZipOnly,
        };
        let size = std::fs::metadata(&file.source).ok().map(|meta| meta.len());
        Self {
            name: file.destination.clone(),
            source: file.source.clone(),
            size,
            action,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::plan_release;
    use crate::config::{FileMode, ProjectConfig, ReleaseFile};

    fn sample_plan(root: &Path) -> ReleasePlan {
        std::fs::write(root.join("README.md"), "readme").unwrap();
        std::fs::write(root.join("app.exe"), "exe").unwrap();
        std::fs::write(root.join("app.ico"), [0u8, 1, 2]).unwrap();
        let mut config = ProjectConfig::starter(root, "app", "app");
        config.project.name = "Demo".to_owned();
        config.windows.product_name = "Demo".to_owned();
        config.windows.file_description = "Demo-Beschreibung".to_owned();
        config.windows.company_name = "Firma".to_owned();
        config.windows.copyright = "Copyright 2026".to_owned();
        config.windows.icon = "app.ico".to_owned();
        config.release.zip = true;
        config.release.zip_name = "{project}-{version}.zip".to_owned();
        config.release.exe_mode = FileMode::Both;
        config.release.files = vec![ReleaseFile {
            source: "README.md".to_owned(),
            destination: "README.md".to_owned(),
            mode: FileMode::Zip,
        }];
        let exe = root.join("app.exe");
        plan_release(
            &config,
            root,
            &exe,
            "app",
            "1.2.0",
            "x86_64-pc-windows-msvc",
        )
        .unwrap()
    }

    #[test]
    fn builds_release_directory_layout() {
        let dir = release_dir(Path::new(r"D:\RustBuild"), "DiskSize", "1.2.0").unwrap();
        assert_eq!(dir, PathBuf::from(r"D:\RustBuild\DiskSize\1.2.0"));
        assert!(release_dir(Path::new(r"D:\RustBuild"), "../böse", "1.2.0").is_err());
        assert!(release_dir(Path::new(r"D:\RustBuild"), "Demo", "1/2").is_err());
        assert!(release_dir(Path::new(""), "Demo", "1.2.0").is_err());
    }

    #[test]
    fn prepares_release_directory_without_overwriting_silently() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("Demo").join("1.2.0");
        assert_eq!(
            prepare_release_directory(&target, false).unwrap(),
            DirectoryState::Created
        );
        // Leeres Verzeichnis darf wiederverwendet werden.
        assert_eq!(
            prepare_release_directory(&target, false).unwrap(),
            DirectoryState::ReusedEmpty
        );
        std::fs::write(target.join("old.txt"), "alt").unwrap();
        let error = prepare_release_directory(&target, false).unwrap_err();
        assert!(error.to_string().contains("existiert bereits"));
        assert!(target.join("old.txt").is_file());
        // Mit ausdrücklicher Bestätigung wird ersetzt.
        assert_eq!(
            prepare_release_directory(&target, true).unwrap(),
            DirectoryState::ReplacedExisting
        );
        assert!(!target.join("old.txt").exists());
    }

    #[test]
    fn copies_files_and_writes_checksums() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let plan = sample_plan(root);
        let release = root.join("out");
        std::fs::create_dir_all(&release).unwrap();
        let copied = copy_planned_files(&plan, &release).unwrap();
        assert_eq!(copied.len(), 2);
        assert!(release.join("app.exe").is_file());
        assert!(release.join("README.md").is_file());
        assert_eq!(copied[0].upload_name.as_deref(), Some("app.exe"));
        assert!(copied[1].upload_name.is_none());

        let zip = create_release_zip(&plan, &release).unwrap().unwrap();
        let zip_sha = sha256_file(&zip).unwrap();
        let mut files = copied;
        files.push(ReleasedFile {
            relative_path: plan.zip_name.clone(),
            absolute_path: zip,
            size: 1,
            sha256: zip_sha.clone(),
            origin: FileOrigin::ZipArchive,
            upload_name: Some(plan.zip_name.clone()),
            in_zip: false,
        });
        let (all, entries) = collect_and_write_checksums(&release, &files).unwrap();
        assert_eq!(entries.len(), 4);
        let content = std::fs::read_to_string(release.join(CHECKSUM_FILE)).unwrap();
        assert!(content.contains(&format!("{zip_sha}  {}", plan.zip_name)));
        assert!(content.contains("  app.exe\n"));
        assert!(!content.contains(CHECKSUM_FILE));
        let checksum = all.last().unwrap();
        assert_eq!(checksum.upload_name.as_deref(), Some(CHECKSUM_FILE));
    }

    #[test]
    fn missing_source_file_produces_clear_error() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let plan = sample_plan(root);
        std::fs::remove_file(root.join("README.md")).unwrap();
        let release = root.join("out");
        std::fs::create_dir_all(&release).unwrap();
        let error = copy_planned_files(&plan, &release).unwrap_err();
        assert!(error.to_string().contains("README.md"));
    }

    #[test]
    fn fails_before_build_on_missing_configuration() {
        let temp = tempfile::tempdir().unwrap();
        let settings = AppSettings {
            release_root: temp.path().join("release").to_string_lossy().into_owned(),
            ..Default::default()
        };
        let observer = &mut NoopObserver;
        let error = run_release(
            temp.path(),
            &settings,
            ReleaseOptions::default(),
            &AtomicBool::new(false),
            observer,
        )
        .unwrap_err();
        assert!(error.to_string().contains("rustbuilder.toml"));
    }

    #[test]
    fn fails_before_build_on_invalid_configuration() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}").unwrap();
        let mut config = ProjectConfig::default();
        config.project.name = "Demo".to_owned();
        config.build.profile = "debug".to_owned();
        config.save_to_project(root).unwrap();
        let cargo_before = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
        let settings = AppSettings {
            release_root: root.join("release").to_string_lossy().into_owned(),
            ..Default::default()
        };
        let observer = &mut NoopObserver;
        let error = run_release(
            root,
            &settings,
            ReleaseOptions::default(),
            &AtomicBool::new(false),
            observer,
        )
        .unwrap_err();
        assert!(error.to_string().contains("build.profile"));
        assert!(!root.join("release").exists());
        // Ein (fehlgeschlagener) Release-Ablauf verändert die Cargo.toml nicht.
        assert_eq!(
            std::fs::read_to_string(root.join("Cargo.toml")).unwrap(),
            cargo_before
        );
    }

    #[test]
    fn plan_accepts_missing_optional_windows_metadata() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let exe = root.join("app.exe");
        let mut config = ProjectConfig::default();
        config.project.name = "Demo".to_owned();
        config.release.zip = false;
        config.release.exe_mode = FileMode::None;
        let plan = plan_release(
            &config,
            root,
            &exe,
            "app",
            "1.2.0",
            "x86_64-pc-windows-msvc",
        )
        .unwrap();
        assert!(!plan.zip);
        assert!(plan.all_configured_files().is_empty());

        // Echte technische Fehler bleiben blockierend.
        config.release.exe_mode = FileMode::Both;
        config.release.files.push(ReleaseFile {
            source: "fehlt.txt".to_owned(),
            destination: "fehlt.txt".to_owned(),
            mode: FileMode::Both,
        });
        let error = plan_release(
            &config,
            root,
            &exe,
            "app",
            "1.2.0",
            "x86_64-pc-windows-msvc",
        )
        .unwrap_err();
        assert!(error.to_string().contains("fehlt.txt"));
    }

    #[cfg(windows)]
    #[test]
    fn release_succeeds_without_optional_windows_metadata_and_preserves_version() {
        if crate::build::find_rc_exe().is_none() {
            eprintln!("rc.exe nicht vorhanden – Release-Test übersprungen");
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let project = root.join("minimal");
        std::fs::create_dir_all(project.join("src")).unwrap();
        std::fs::write(
            project.join("Cargo.toml"),
            "[package]\nname = \"minimalrel\"\nversion = \"1.4.2\"\nedition = \"2021\"\n",
        )
        .unwrap();
        std::fs::write(project.join("src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(project.join("README.md"), "readme").unwrap();
        let mut config = ProjectConfig::default();
        config.project.name = "MinimalRel".to_owned();
        config.release.zip = false;
        config.release.exe_mode = FileMode::Upload;
        config.release.files.push(ReleaseFile {
            source: "README.md".to_owned(),
            destination: "README.md".to_owned(),
            mode: FileMode::Zip,
        });
        config.save_to_project(&project).unwrap();
        let manifest_before = std::fs::read_to_string(project.join("Cargo.toml")).unwrap();
        let settings = AppSettings {
            release_root: root.join("release").to_string_lossy().into_owned(),
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut observer = NoopObserver;
        let result = run_release(
            &project,
            &settings,
            ReleaseOptions::default(),
            &cancel,
            &mut observer,
        )
        .unwrap();
        assert_eq!(result.version, "1.4.2");
        assert_eq!(result.windows_version, "1.4.2.0");
        assert!(
            result
                .files
                .iter()
                .any(|file| file.relative_path == "minimalrel.exe")
        );
        // Ohne ZIP wird kein Archiv erstellt und reine ZIP-Dateien werden
        // weder kopiert noch aufgeführt.
        assert!(result.zip_path.is_none());
        assert!(result.zip_name.is_none());
        assert!(!result.release_dir.join("README.md").exists());
        assert!(
            result
                .files
                .iter()
                .all(|file| !file.relative_path.ends_with(".zip"))
        );
        assert!(
            result
                .files
                .iter()
                .any(|file| file.relative_path == CHECKSUM_FILE)
        );
        assert_eq!(
            std::fs::read_to_string(project.join("Cargo.toml")).unwrap(),
            manifest_before
        );
    }

    #[cfg(windows)]
    #[test]
    fn release_builds_all_configured_binaries_with_own_resources() {
        if crate::build::find_rc_exe().is_none() {
            eprintln!("rc.exe nicht vorhanden - Multi-Binary-Release-Test übersprungen");
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let project = root.join("multirel");
        std::fs::create_dir_all(project.join("src/bin")).unwrap();
        std::fs::write(
            project.join("Cargo.toml"),
            "[package]\nname = \"multirel\"\nversion = \"2.0.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        std::fs::write(project.join("src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(project.join("src/bin/multirel-cli.rs"), "fn main() {}\n").unwrap();
        let mut config = ProjectConfig::default();
        config.project.name = "MultiRel".to_owned();
        config.build.bins = vec!["multirel".to_owned(), "multirel-cli".to_owned()];
        config.windows.product_name = "MultiRel".to_owned();
        config.release.zip = false;
        config.release.exe_mode = FileMode::Upload;
        config.save_to_project(&project).unwrap();
        let manifest_before = std::fs::read_to_string(project.join("Cargo.toml")).unwrap();
        let settings = AppSettings {
            release_root: root.join("release").to_string_lossy().into_owned(),
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut observer = NoopObserver;
        let result = run_release(
            &project,
            &settings,
            ReleaseOptions::default(),
            &cancel,
            &mut observer,
        )
        .unwrap();
        assert_eq!(result.version, "2.0.0");
        assert_eq!(result.exe_paths.len(), 2);
        for name in ["multirel.exe", "multirel-cli.exe", CHECKSUM_FILE] {
            assert!(
                result.files.iter().any(|file| file.relative_path == name),
                "Datei {name} fehlt im Release: {:?}",
                result
                    .files
                    .iter()
                    .map(|file| &file.relative_path)
                    .collect::<Vec<_>>()
            );
            assert!(result.release_dir.join(name).is_file());
        }
        assert!(result.zip_path.is_none());
        assert!(
            result
                .files
                .iter()
                .all(|file| !file.relative_path.ends_with(".zip"))
        );
        let checksums = std::fs::read_to_string(result.release_dir.join(CHECKSUM_FILE)).unwrap();
        assert!(checksums.contains("  multirel.exe\n"));
        assert!(checksums.contains("  multirel-cli.exe\n"));

        for bin in ["multirel", "multirel-cli"] {
            let exe = result.release_dir.join(format!("{bin}.exe"));
            let script = format!(
                "$v=(Get-Item -LiteralPath '{}').VersionInfo; \
                 $v.ProductName; $v.FileVersion; $v.OriginalFilename; $v.InternalName",
                exe.display()
            );
            let output = std::process::Command::new("powershell")
                .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                .output()
                .unwrap();
            assert!(output.status.success());
            let text = String::from_utf8_lossy(&output.stdout);
            let values: Vec<&str> = text.lines().map(str::trim).collect();
            assert_eq!(values[0], "MultiRel", "ProductName: {text}");
            assert!(
                values[1].starts_with("2.0.0"),
                "FileVersion ({bin}): {text}"
            );
            assert_eq!(
                values[2],
                format!("{bin}.exe"),
                "OriginalFilename ({bin}): {text}"
            );
            assert_eq!(values[3], bin, "InternalName ({bin}): {text}");
        }
        assert_eq!(
            std::fs::read_to_string(project.join("Cargo.toml")).unwrap(),
            manifest_before
        );
    }

    #[cfg(windows)]
    #[test]
    fn release_builds_targets_from_multiple_workspace_packages() {
        if crate::build::find_rc_exe().is_none() {
            eprintln!("rc.exe nicht vorhanden - Workspace-Release-Test übersprungen");
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let project = root.join("multitarget");
        std::fs::create_dir_all(project.join("app/src")).unwrap();
        std::fs::create_dir_all(project.join("cli/src")).unwrap();
        std::fs::write(
            project.join("Cargo.toml"),
            "[workspace]\nmembers = [\"app\", \"cli\"]\nresolver = \"2\"\n\n\
             [workspace.package]\nversion = \"3.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        std::fs::write(
            project.join("app/Cargo.toml"),
            "[package]\nname = \"multitarget-app\"\nversion.workspace = true\nedition.workspace = true\n",
        )
        .unwrap();
        std::fs::write(project.join("app/src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(
            project.join("cli/Cargo.toml"),
            "[package]\nname = \"multitarget-cli\"\nversion.workspace = true\nedition.workspace = true\n",
        )
        .unwrap();
        std::fs::write(project.join("cli/src/main.rs"), "fn main() {}\n").unwrap();
        let mut config = ProjectConfig::default();
        config.project.name = "MultiTarget".to_owned();
        config.build.package = "multitarget-app".to_owned();
        config.build.targets = vec![
            crate::config::BuildTarget {
                package: "multitarget-app".to_owned(),
                bin: "multitarget-app".to_owned(),
            },
            crate::config::BuildTarget {
                package: "multitarget-cli".to_owned(),
                bin: "multitarget-cli".to_owned(),
            },
        ];
        config.windows.product_name = "MultiTarget".to_owned();
        config.release.zip = false;
        config.release.exe_mode = FileMode::Upload;
        config.save_to_project(&project).unwrap();
        let settings = AppSettings {
            release_root: root.join("release").to_string_lossy().into_owned(),
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let mut observer = NoopObserver;
        let result = run_release(
            &project,
            &settings,
            ReleaseOptions::default(),
            &cancel,
            &mut observer,
        )
        .unwrap();
        assert_eq!(result.version, "3.1.0");
        assert_eq!(result.exe_paths.len(), 2);
        for name in ["multitarget-app.exe", "multitarget-cli.exe", CHECKSUM_FILE] {
            assert!(
                result.release_dir.join(name).is_file(),
                "Datei {name} fehlt"
            );
        }
        for (bin, package) in [
            ("multitarget-app", "multitarget-app"),
            ("multitarget-cli", "multitarget-cli"),
        ] {
            let exe = result.release_dir.join(format!("{bin}.exe"));
            let script = format!(
                "$v=(Get-Item -LiteralPath '{}').VersionInfo; \
                 $v.ProductName; $v.FileVersion; $v.OriginalFilename; $v.InternalName",
                exe.display()
            );
            let output = std::process::Command::new("powershell")
                .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                .output()
                .unwrap();
            assert!(output.status.success());
            let text = String::from_utf8_lossy(&output.stdout);
            let values: Vec<&str> = text.lines().map(str::trim).collect();
            assert_eq!(values[0], "MultiTarget", "ProductName ({package}): {text}");
            assert!(
                values[1].starts_with("3.1.0"),
                "FileVersion ({package}): {text}"
            );
            assert_eq!(
                values[2],
                format!("{bin}.exe"),
                "OriginalFilename ({package}): {text}"
            );
            assert_eq!(values[3], bin, "InternalName ({package}): {text}");
        }
    }

    #[test]
    fn preview_lists_uploaded_zip_and_checksum_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let plan = sample_plan(root);
        let preview = preview_upload_files(&plan);
        assert_eq!(preview.len(), 4);
        assert_eq!(preview[0].name, "app.exe");
        assert_eq!(preview[0].action, PreviewAction::UploadAndZip);
        assert!(preview[0].size.is_some());
        assert_eq!(preview[1].action, PreviewAction::ZipOnly);
        assert_eq!(preview[2].name, "Demo-1.2.0.zip");
        assert_eq!(preview[3].name, CHECKSUM_FILE);
    }
}
