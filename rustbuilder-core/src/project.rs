//! Erkennung und Analyse lokaler Rust-Projekte.

use crate::config::{BuildSection, BuildTarget};
use rust_core_error::{CoreError, Result};
use rust_core_process::output::execute_and_capture_hidden;
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
pub struct CargoMetadata {
    pub packages: Vec<CargoPackage>,
    pub target_directory: String,
    /// Wurzelverzeichnis des Cargo-Workspaces (bei Einzelpaketen das Projektverzeichnis).
    #[serde(default)]
    pub workspace_root: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CargoPackage {
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub manifest_path: String,
    #[serde(default)]
    pub targets: Vec<CargoTarget>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CargoTarget {
    pub name: String,
    #[serde(default)]
    pub kind: Vec<String>,
    #[serde(default)]
    pub src_path: String,
}

impl CargoTarget {
    pub fn is_binary(&self) -> bool {
        self.kind.iter().any(|kind| kind == "bin")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitInfo {
    pub available: bool,
    pub branch: Option<String>,
    pub last_commit: Option<String>,
    pub dirty: bool,
}

pub fn cargo_program() -> String {
    std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned())
}

pub fn rustc_program() -> String {
    std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned())
}

pub fn ensure_cargo_project(project_dir: &Path) -> Result<PathBuf> {
    let manifest = project_dir.join("Cargo.toml");
    if !manifest.is_file() {
        return Err(CoreError::Validation(format!(
            "Kein Cargo-Projekt: '{}' fehlt",
            manifest.display()
        )));
    }
    Ok(manifest)
}

/// Lädt die Cargo-Metadaten eines Projekts (ohne Abhängigkeitsauflösung).
pub fn load_cargo_metadata(project_dir: &Path) -> Result<CargoMetadata> {
    let manifest = ensure_cargo_project(project_dir)?;
    let manifest_text = manifest.to_string_lossy().into_owned();
    let output = execute_and_capture_hidden(
        &cargo_program(),
        &[
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--manifest-path",
            &manifest_text,
        ],
    )?;
    if !output.success {
        let details = if output.stderr.trim().is_empty() {
            output.stdout.trim().to_owned()
        } else {
            output.stderr.trim().to_owned()
        };
        return Err(CoreError::Process(format!(
            "cargo metadata fehlgeschlagen: {details}"
        )));
    }
    let metadata: CargoMetadata = serde_json::from_str(&output.stdout)
        .map_err(|error| CoreError::General(format!("Cargo-Metadaten ungültig: {error}")))?;
    if metadata.packages.is_empty() {
        return Err(CoreError::Validation(
            "Cargo-Projekt enthält keine Pakete".to_owned(),
        ));
    }
    Ok(metadata)
}

/// Liest die führende Version direkt aus einer `Cargo.toml`.
///
/// Unterstützt `[package] version = "..."` sowie
/// `version.workspace = true` mit `[workspace.package] version`.
pub fn read_cargo_version(manifest_or_dir: &Path) -> Result<String> {
    let manifest = if manifest_or_dir.is_dir() {
        manifest_or_dir.join("Cargo.toml")
    } else {
        manifest_or_dir.to_path_buf()
    };
    let content = std::fs::read_to_string(&manifest).map_err(|error| {
        CoreError::Filesystem(format!(
            "Cargo.toml '{}' kann nicht gelesen werden: {error}",
            manifest.display()
        ))
    })?;
    let value: toml::Value = toml::from_str(&content)
        .map_err(|error| CoreError::Config(format!("Cargo.toml ist ungültig: {error}")))?;
    if let Some(version) = value
        .get("package")
        .and_then(|package| package.get("version"))
    {
        if let Some(text) = version.as_str() {
            return Ok(text.trim().to_owned());
        }
        if version
            .as_table()
            .and_then(|table| table.get("workspace"))
            .and_then(|flag| flag.as_bool())
            == Some(true)
        {
            return workspace_version(&manifest);
        }
    }
    Err(CoreError::Validation(format!(
        "Keine Paketversion in '{}' gefunden",
        manifest.display()
    )))
}

fn workspace_version(manifest: &Path) -> Result<String> {
    let mut current = manifest.parent().map(Path::to_path_buf);
    while let Some(directory) = current {
        let candidate = directory.join("Cargo.toml");
        if candidate.is_file() {
            let content = std::fs::read_to_string(&candidate).map_err(|error| {
                CoreError::Filesystem(format!(
                    "Cargo.toml '{}' kann nicht gelesen werden: {error}",
                    candidate.display()
                ))
            })?;
            if let Ok(value) = toml::from_str::<toml::Value>(&content)
                && let Some(version) = value
                    .get("workspace")
                    .and_then(|workspace| workspace.get("package"))
                    .and_then(|package| package.get("version"))
                    .and_then(|version| version.as_str())
            {
                return Ok(version.trim().to_owned());
            }
        }
        current = directory.parent().map(Path::to_path_buf);
    }
    Err(CoreError::Validation(format!(
        "Workspace-Version für '{}' nicht gefunden",
        manifest.display()
    )))
}

/// Herkunft der führenden Version innerhalb eines Cargo-Projekts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionSource {
    /// `[package] version = "..."` im Manifest des gewählten Pakets.
    Package,
    /// `[workspace.package] version = "..."` im Workspace-Wurzelmanifest
    /// (das Paket verwendet `version.workspace = true`).
    Workspace,
}

impl VersionSource {
    pub fn label(self) -> &'static str {
        match self {
            VersionSource::Package => "Paket-Cargo.toml",
            VersionSource::Workspace => "Workspace-Cargo.toml ([workspace.package])",
        }
    }
}

/// Maßgebliche Version eines Projekts samt zuständigem Manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectVersion {
    pub version: String,
    /// Manifest, das die Version tatsächlich enthält und geändert werden muss.
    pub manifest_path: PathBuf,
    /// Workspace-Wurzelverzeichnis (für `Cargo.lock`).
    pub workspace_root: PathBuf,
    pub source: VersionSource,
}

/// Ermittelt die führende Cargo-Version eines Projekts inklusive
/// Paket-/Workspace-Auswahl.
pub fn read_project_version(
    project_dir: &Path,
    package_hint: &str,
    project_hint: &str,
) -> Result<String> {
    resolve_project_version(project_dir, package_hint, project_hint).map(|info| info.version)
}

/// Ermittelt die maßgebliche Version und das zuständige Manifest.
///
/// Bei `version.workspace = true` wird das tatsächlich zuständige
/// Workspace-Wurzelmanifest über `cargo metadata` bestimmt.
pub fn resolve_project_version(
    project_dir: &Path,
    package_hint: &str,
    project_hint: &str,
) -> Result<ProjectVersion> {
    let metadata = load_cargo_metadata(project_dir)?;
    let package = select_package(&metadata, package_hint, project_hint)?;
    let manifest = if package.manifest_path.is_empty() {
        project_dir.join("Cargo.toml")
    } else {
        PathBuf::from(&package.manifest_path)
    };
    let workspace_root = if metadata.workspace_root.trim().is_empty() {
        manifest
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| project_dir.to_path_buf())
    } else {
        PathBuf::from(metadata.workspace_root.trim())
    };
    resolve_version_for_manifest(&manifest, Some(&workspace_root))
}

/// Liest die maßgebliche Version aus einem Manifest.
///
/// `workspace_root` ist das von `cargo metadata` gemeldete Wurzelverzeichnis.
/// Fehlt es, wird bei `version.workspace = true` in den übergeordneten
/// Verzeichnissen nach dem Workspace-Manifest gesucht.
pub fn resolve_version_for_manifest(
    manifest: &Path,
    workspace_root: Option<&Path>,
) -> Result<ProjectVersion> {
    let content = std::fs::read_to_string(manifest).map_err(|error| {
        CoreError::Filesystem(format!(
            "Cargo.toml '{}' kann nicht gelesen werden: {error}",
            manifest.display()
        ))
    })?;
    let value: toml::Value = toml::from_str(&content)
        .map_err(|error| CoreError::Config(format!("Cargo.toml ist ungültig: {error}")))?;
    let version_value = value
        .get("package")
        .and_then(|package| package.get("version"))
        .ok_or_else(|| {
            CoreError::Validation(format!(
                "Keine Paketversion in '{}' gefunden",
                manifest.display()
            ))
        })?;
    match version_value {
        toml::Value::String(text) => {
            let version = validate_cargo_version(text, manifest)?;
            Ok(ProjectVersion {
                version,
                manifest_path: manifest.to_path_buf(),
                workspace_root: workspace_root
                    .map(Path::to_path_buf)
                    .or_else(|| manifest.parent().map(Path::to_path_buf))
                    .unwrap_or_default(),
                source: VersionSource::Package,
            })
        }
        toml::Value::Table(table)
            if table.get("workspace").and_then(toml::Value::as_bool) == Some(true) =>
        {
            let root_manifest = locate_workspace_manifest(manifest, workspace_root)?;
            let root_content = std::fs::read_to_string(&root_manifest).map_err(|error| {
                CoreError::Filesystem(format!(
                    "Workspace-Cargo.toml '{}' kann nicht gelesen werden: {error}",
                    root_manifest.display()
                ))
            })?;
            let root_value: toml::Value = toml::from_str(&root_content).map_err(|error| {
                CoreError::Config(format!(
                    "Workspace-Cargo.toml '{}' ist ungültig: {error}",
                    root_manifest.display()
                ))
            })?;
            let text = root_value
                .get("workspace")
                .and_then(|workspace| workspace.get("package"))
                .and_then(|package| package.get("version"))
                .and_then(toml::Value::as_str)
                .ok_or_else(|| {
                    CoreError::Validation(format!(
                        "Workspace-Version in '{}' nicht gefunden (workspace.package.version)",
                        root_manifest.display()
                    ))
                })?;
            let version = validate_cargo_version(text, &root_manifest)?;
            let root_dir = root_manifest
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default();
            Ok(ProjectVersion {
                version,
                manifest_path: root_manifest,
                workspace_root: root_dir,
                source: VersionSource::Workspace,
            })
        }
        _ => Err(CoreError::Validation(format!(
            "Keine Paketversion in '{}' gefunden",
            manifest.display()
        ))),
    }
}

fn validate_cargo_version(text: &str, manifest: &Path) -> Result<String> {
    let version = text.trim();
    semver::Version::parse(version).map_err(|error| {
        CoreError::Validation(format!(
            "Ungültige Cargo-Version '{version}' in '{}': {error}",
            manifest.display()
        ))
    })?;
    Ok(version.to_owned())
}

fn locate_workspace_manifest(manifest: &Path, workspace_root: Option<&Path>) -> Result<PathBuf> {
    if let Some(root) = workspace_root {
        let candidate = root.join("Cargo.toml");
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    let mut current = manifest.parent().map(Path::to_path_buf);
    while let Some(directory) = current {
        let candidate = directory.join("Cargo.toml");
        if candidate.is_file()
            && let Ok(content) = std::fs::read_to_string(&candidate)
            && let Ok(value) = toml::from_str::<toml::Value>(&content)
            && value
                .get("workspace")
                .and_then(|workspace| workspace.get("package"))
                .and_then(|package| package.get("version"))
                .and_then(toml::Value::as_str)
                .is_some()
        {
            return Ok(candidate);
        }
        current = directory.parent().map(Path::to_path_buf);
    }
    Err(CoreError::Validation(format!(
        "Workspace-Manifest für '{}' nicht gefunden",
        manifest.display()
    )))
}

/// Wählt das zu bauende Paket aus.
pub fn select_package<'a>(
    metadata: &'a CargoMetadata,
    package_name: &str,
    project_name: &str,
) -> Result<&'a CargoPackage> {
    let package_name = package_name.trim();
    if !package_name.is_empty() {
        return metadata
            .packages
            .iter()
            .find(|package| package.name == package_name)
            .ok_or_else(|| {
                CoreError::Validation(format!("Cargo-Paket '{package_name}' wurde nicht gefunden"))
            });
    }
    if metadata.packages.len() == 1 {
        return Ok(&metadata.packages[0]);
    }
    let project_name = project_name.trim();
    if !project_name.is_empty()
        && let Some(package) = metadata
            .packages
            .iter()
            .find(|package| package.name.eq_ignore_ascii_case(project_name))
    {
        return Ok(package);
    }
    let names = metadata
        .packages
        .iter()
        .map(|package| package.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    Err(CoreError::Validation(format!(
        "build.package muss eines der Pakete auswählen: {names}"
    )))
}

/// Wählt das ausführbare Ziel eines Pakets aus.
pub fn select_bin<'a>(package: &'a CargoPackage, bin_name: &str) -> Result<&'a CargoTarget> {
    let bin_name = bin_name.trim();
    let binaries: Vec<&CargoTarget> = package
        .targets
        .iter()
        .filter(|target| target.is_binary())
        .collect();
    if !bin_name.is_empty() {
        return binaries
            .into_iter()
            .find(|target| target.name == bin_name)
            .ok_or_else(|| {
                CoreError::Validation(format!(
                    "Ausführbares Ziel '{bin_name}' wurde im Paket '{}' nicht gefunden",
                    package.name
                ))
            });
    }
    match binaries.as_slice() {
        [single] => Ok(*single),
        [] => Err(CoreError::Validation(format!(
            "Paket '{}' enthält kein ausführbares Ziel",
            package.name
        ))),
        many => {
            let names = many
                .iter()
                .map(|target| target.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            Err(CoreError::Validation(format!(
                "Bitte build.bin im Paket '{}' auswählen: {names}",
                package.name
            )))
        }
    }
}

/// Wählt alle zu bauenden ausführbaren Ziele eines Pakets aus.
///
/// Ist `bin_names` nicht leer (ohne leere Einträge), werden alle dort
/// genannten Binaries in der angegebenen Reihenfolge geliefert. Andernfalls
/// gilt die bisherige Einzelauswahl über `bin_hint` (siehe [`select_bin`]).
pub fn select_bins<'a>(
    package: &'a CargoPackage,
    bin_names: &[String],
    bin_hint: &str,
) -> Result<Vec<&'a CargoTarget>> {
    let requested: Vec<&str> = bin_names
        .iter()
        .map(|name| name.trim())
        .filter(|name| !name.is_empty())
        .collect();
    if requested.is_empty() {
        return select_bin(package, bin_hint).map(|binary| vec![binary]);
    }
    let binaries: Vec<&CargoTarget> = package
        .targets
        .iter()
        .filter(|target| target.is_binary())
        .collect();
    let mut selected = Vec::new();
    let mut seen = Vec::new();
    for name in requested {
        if seen.contains(&name) {
            continue;
        }
        let Some(binary) = binaries.iter().find(|target| target.name == name) else {
            let names = binaries
                .iter()
                .map(|target| target.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(CoreError::Validation(format!(
                "build.bins: Ausführbares Ziel '{name}' wurde im Paket '{}' nicht gefunden (vorhanden: {names})",
                package.name
            )));
        };
        seen.push(name);
        selected.push(*binary);
    }
    Ok(selected)
}

/// Wählt alle zu bauenden Paket-/Binärziele aus.
///
/// Reihenfolge der Auswertung:
/// 1. `build.targets`: explizite Ziele aus Paket und Binary, auch über
///    mehrere Workspace-Pakete hinweg.
/// 2. `build.bins`: mehrere Binaries im Paket `build.package`.
/// 3. `build.bin` bzw. automatische Erkennung bei genau einem Binary.
pub fn select_build_targets(
    metadata: &CargoMetadata,
    build: &BuildSection,
    project_name: &str,
) -> Result<Vec<BuildTarget>> {
    if !build.targets.is_empty() {
        let mut selected = Vec::new();
        let mut seen_bins: Vec<String> = Vec::new();
        for (index, target) in build.targets.iter().enumerate() {
            let package_name = target.package.trim();
            let bin_name = target.bin.trim();
            if package_name.is_empty() {
                return Err(CoreError::Validation(format!(
                    "build.targets[{}]: package fehlt",
                    index + 1
                )));
            }
            if bin_name.is_empty() {
                return Err(CoreError::Validation(format!(
                    "build.targets[{}]: bin fehlt (Paket '{package_name}')",
                    index + 1
                )));
            }
            let package = metadata
                .packages
                .iter()
                .find(|package| package.name == package_name)
                .ok_or_else(|| {
                    CoreError::Validation(format!(
                        "build.targets[{}]: Cargo-Paket '{package_name}' wurde nicht gefunden",
                        index + 1
                    ))
                })?;
            let binary = select_bin(package, bin_name).map_err(|error| {
                CoreError::Validation(format!("build.targets[{}]: {error}", index + 1))
            })?;
            let key = binary.name.to_lowercase();
            if seen_bins.contains(&key) {
                return Err(CoreError::Validation(format!(
                    "build.targets: Binary '{}' ist mehrfach eingetragen (EXE-Namen müssen eindeutig sein)",
                    binary.name
                )));
            }
            seen_bins.push(key);
            selected.push(BuildTarget {
                package: package.name.clone(),
                bin: binary.name.clone(),
            });
        }
        return Ok(selected);
    }
    let package = select_package(metadata, &build.package, project_name)?;
    let binaries = select_bins(package, &build.bins, &build.bin)?;
    Ok(binaries
        .into_iter()
        .map(|binary| BuildTarget {
            package: package.name.clone(),
            bin: binary.name.clone(),
        })
        .collect())
}

/// Ermittelt das Host-Ziel-Triple von rustc.
pub fn host_target() -> String {
    if let Ok(output) = execute_and_capture_hidden(&rustc_program(), &["-vV"])
        && output.success
    {
        for line in output.stdout.lines() {
            if let Some(value) = line.strip_prefix("host:") {
                return value.trim().to_owned();
            }
        }
    }
    "x86_64-pc-windows-msvc".to_owned()
}

/// Liest Git-Informationen eines Projektverzeichnisses.
pub fn git_info(project_dir: &Path) -> GitInfo {
    let directory = project_dir.to_string_lossy().into_owned();
    let inside = execute_and_capture_hidden(
        "git",
        &["-C", &directory, "rev-parse", "--is-inside-work-tree"],
    );
    let Ok(inside) = inside else {
        return GitInfo::default();
    };
    if !inside.success || inside.stdout.trim() != "true" {
        return GitInfo::default();
    }
    let branch = execute_and_capture_hidden(
        "git",
        &["-C", &directory, "rev-parse", "--abbrev-ref", "HEAD"],
    )
    .ok()
    .filter(|output| output.success)
    .map(|output| output.stdout.trim().to_owned())
    .filter(|value| !value.is_empty());
    let last_commit =
        execute_and_capture_hidden("git", &["-C", &directory, "log", "-1", "--format=%h %s"])
            .ok()
            .filter(|output| output.success)
            .map(|output| output.stdout.trim().to_owned())
            .filter(|value| !value.is_empty());
    let dirty = execute_and_capture_hidden("git", &["-C", &directory, "status", "--porcelain"])
        .ok()
        .filter(|output| output.success)
        .is_some_and(|output| !output.stdout.trim().is_empty());
    GitInfo {
        available: true,
        branch,
        last_commit,
        dirty,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_package_version_from_cargo_toml() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(
            directory.path().join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"1.2.3\"\n",
        )
        .unwrap();
        assert_eq!(read_cargo_version(directory.path()).unwrap(), "1.2.3");
    }

    #[test]
    fn reads_workspace_inherited_version() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(
            directory.path().join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/a\"]\n\n[workspace.package]\nversion = \"2.5.0\"\n",
        )
        .unwrap();
        let member = directory.path().join("crates/a");
        std::fs::create_dir_all(&member).unwrap();
        std::fs::write(
            member.join("Cargo.toml"),
            "[package]\nname = \"a\"\nversion.workspace = true\n",
        )
        .unwrap();
        assert_eq!(read_cargo_version(&member).unwrap(), "2.5.0");
    }

    #[test]
    fn selects_package_and_binary() {
        let metadata: CargoMetadata = serde_json::from_str(
            r#"{
                "target_directory": "target",
                "packages": [
                    {
                        "name": "app-gui",
                        "version": "1.0.0",
                        "targets": [
                            {"name": "app-gui", "kind": ["bin"]},
                            {"name": "app-lib", "kind": ["lib"]}
                        ]
                    }
                ]
            }"#,
        )
        .unwrap();
        let package = select_package(&metadata, "", "app").unwrap();
        assert_eq!(package.name, "app-gui");
        assert_eq!(select_bin(package, "").unwrap().name, "app-gui");
        assert!(select_bin(package, "anderes").is_err());
    }

    #[test]
    fn requires_explicit_bin_when_multiple_exist() {
        let metadata: CargoMetadata = serde_json::from_str(
            r#"{
                "target_directory": "target",
                "packages": [
                    {
                        "name": "demo",
                        "version": "0.1.0",
                        "targets": [
                            {"name": "eins", "kind": ["bin"]},
                            {"name": "zwei", "kind": ["bin"]}
                        ]
                    }
                ]
            }"#,
        )
        .unwrap();
        let package = select_package(&metadata, "demo", "").unwrap();
        assert!(select_bin(package, "").is_err());
        assert_eq!(select_bin(package, "zwei").unwrap().name, "zwei");
    }

    #[test]
    fn selects_multiple_bins_and_rejects_unknown_names() {
        let metadata: CargoMetadata = serde_json::from_str(
            r#"{
                "target_directory": "target",
                "packages": [
                    {
                        "name": "demo",
                        "version": "0.1.0",
                        "targets": [
                            {"name": "eins", "kind": ["bin"]},
                            {"name": "zwei", "kind": ["bin"]},
                            {"name": "lib", "kind": ["lib"]}
                        ]
                    }
                ]
            }"#,
        )
        .unwrap();
        let package = select_package(&metadata, "demo", "").unwrap();
        let names: Vec<&str> = select_bins(
            package,
            &["zwei".to_owned(), "eins".to_owned(), "zwei".to_owned()],
            "",
        )
        .unwrap()
        .iter()
        .map(|binary| binary.name.as_str())
        .collect();
        assert_eq!(names, vec!["zwei", "eins"]);
        // Leere Liste fällt auf die Einzelauswahl zurück.
        assert_eq!(select_bins(package, &[], "eins").unwrap().len(), 1);
        let error = select_bins(package, &["fehlt".to_owned()], "").unwrap_err();
        assert!(error.to_string().contains("fehlt"));
    }

    #[test]
    fn selects_targets_across_workspace_packages() {
        let metadata: CargoMetadata = serde_json::from_str(
            r#"{
                "target_directory": "target",
                "packages": [
                    {
                        "name": "archive",
                        "version": "0.2.2",
                        "targets": [{"name": "archive", "kind": ["bin"]}]
                    },
                    {
                        "name": "archive-cli",
                        "version": "0.2.2",
                        "targets": [
                            {"name": "archive-cli", "kind": ["bin"]},
                            {"name": "archive", "kind": ["bin"]}
                        ]
                    },
                    {
                        "name": "archive-core",
                        "version": "0.2.2",
                        "targets": [{"name": "archive-core", "kind": ["lib"]}]
                    }
                ]
            }"#,
        )
        .unwrap();
        let mut build = BuildSection {
            package: "archive".to_owned(),
            bin: "archive".to_owned(),
            targets: vec![
                BuildTarget {
                    package: "archive".to_owned(),
                    bin: "archive".to_owned(),
                },
                BuildTarget {
                    package: "archive-cli".to_owned(),
                    bin: "archive-cli".to_owned(),
                },
            ],
            ..Default::default()
        };
        let targets = select_build_targets(&metadata, &build, "ArchiveTool").unwrap();
        assert_eq!(targets, build.targets);
        // build.targets hat Vorrang vor bins/bin.
        build.bins = vec!["archive".to_owned()];
        assert_eq!(
            select_build_targets(&metadata, &build, "ArchiveTool").unwrap(),
            build.targets
        );
        // Unbekanntes Paket/Binary wird mit verständlicher Meldung abgelehnt.
        build.targets[1].bin = "fehlt".to_owned();
        let error = select_build_targets(&metadata, &build, "ArchiveTool").unwrap_err();
        assert!(error.to_string().contains("fehlt"));
        build.targets[1].package = "fehlt".to_owned();
        let error = select_build_targets(&metadata, &build, "ArchiveTool").unwrap_err();
        assert!(error.to_string().contains("build.targets[2]"));
        // Doppelte EXE-Namen (auch aus verschiedenen Paketen, ohne
        // Groß-/Kleinschreibung) sind ungültig.
        build.targets = vec![
            BuildTarget {
                package: "archive".to_owned(),
                bin: "archive".to_owned(),
            },
            BuildTarget {
                package: "archive-cli".to_owned(),
                bin: "archive".to_owned(),
            },
        ];
        let error = select_build_targets(&metadata, &build, "ArchiveTool").unwrap_err();
        assert!(error.to_string().contains("mehrfach"));
    }

    #[test]
    fn falls_back_to_bins_within_selected_package() {
        let metadata: CargoMetadata = serde_json::from_str(
            r#"{
                "target_directory": "target",
                "packages": [
                    {
                        "name": "demo",
                        "version": "0.1.0",
                        "targets": [
                            {"name": "demo", "kind": ["bin"]},
                            {"name": "demo-cli", "kind": ["bin"]}
                        ]
                    }
                ]
            }"#,
        )
        .unwrap();
        let build = BuildSection {
            package: "demo".to_owned(),
            bins: vec!["demo".to_owned(), "demo-cli".to_owned()],
            ..Default::default()
        };
        let targets = select_build_targets(&metadata, &build, "").unwrap();
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].bin, "demo");
        assert_eq!(targets[1].bin, "demo-cli");
        assert!(targets.iter().all(|target| target.package == "demo"));
    }
}
