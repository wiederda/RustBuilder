//! Versionsverwaltung, Platzhalterersetzung und CHANGELOG-Auswertung.

use crate::project::{VersionSource, cargo_program, resolve_project_version};
use rust_core_error::{CoreError, Result};
use rust_core_process::execution::configure_hidden_console;
use semver::Version;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Parst eine Version mit optionalem führendem `v`.
pub fn parse_version(input: &str) -> Result<Version> {
    let trimmed = input.trim();
    let without_v = trimmed.strip_prefix('v').unwrap_or(trimmed);
    Version::parse(without_v)
        .map_err(|error| CoreError::Validation(format!("Ungültige Version '{input}': {error}")))
}

/// Art der automatischen Versionserhöhung.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionBump {
    /// `1.2.0` → `1.2.1`
    Patch,
    /// `1.2.0` → `1.3.0`
    Minor,
    /// `1.2.0` → `2.0.0`
    Major,
}

/// Erhöht eine Version nach SemVer-Regeln (ohne Vorabkennzeichnung).
pub fn bump_version(version: &Version, bump: VersionBump) -> Version {
    match bump {
        VersionBump::Patch => Version::new(version.major, version.minor, version.patch + 1),
        VersionBump::Minor => Version::new(version.major, version.minor + 1, 0),
        VersionBump::Major => Version::new(version.major + 1, 0, 0),
    }
}

/// Gewünschte Versionsänderung. Wird erst nach Bestätigung angewendet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionChangeRequest {
    Patch,
    Minor,
    Major,
    /// Manuelle Eingabe einer SemVer-Version (z. B. `1.4.0`).
    Set(String),
}

impl VersionChangeRequest {
    pub fn label(&self) -> &'static str {
        match self {
            VersionChangeRequest::Patch => "Patch",
            VersionChangeRequest::Minor => "Minor",
            VersionChangeRequest::Major => "Major",
            VersionChangeRequest::Set(_) => "Manuell",
        }
    }

    /// Berechnet die Zielversion für eine gegebene Ausgangsversion.
    pub fn target_version(&self, current: &Version) -> Result<Version> {
        match self {
            VersionChangeRequest::Patch => Ok(bump_version(current, VersionBump::Patch)),
            VersionChangeRequest::Minor => Ok(bump_version(current, VersionBump::Minor)),
            VersionChangeRequest::Major => Ok(bump_version(current, VersionBump::Major)),
            VersionChangeRequest::Set(input) => {
                let text = input.trim();
                if text.is_empty() {
                    return Err(CoreError::Validation(
                        "Neue Version darf nicht leer sein (erwartet: SemVer wie 1.2.3)".to_owned(),
                    ));
                }
                Version::parse(text).map_err(|error| {
                    CoreError::Validation(format!(
                        "Ungültige Version '{input}': {error}. Erwartet wird eine gültige \
                         SemVer-Angabe wie 1.2.3"
                    ))
                })
            }
        }
    }
}

/// Ergebnis einer durchgeführten Versionsänderung.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionChange {
    pub previous: String,
    pub new: String,
    /// Manifest, in dem die Version geändert wurde.
    pub manifest_path: PathBuf,
    pub source: VersionSource,
    /// Pfad der aktualisierten `Cargo.lock`, sofern vorhanden.
    pub lockfile_path: Option<PathBuf>,
    pub lockfile_updated: bool,
}

/// Ändert die maßgebliche Projektversion in der zuständigen `Cargo.toml`.
///
/// Die Funktion schreibt nur, wenn `confirmed == true`. Ohne Bestätigung wird
/// keine Datei verändert. Kommentare und Formatierung der TOML-Datei bleiben
/// weitgehend erhalten. Eine vorhandene `Cargo.lock` im Workspace wird über
/// `cargo update --workspace` konsistent aktualisiert; schlägt das fehl, wird
/// die Änderung an der `Cargo.toml` zurückgenommen.
pub fn change_project_version(
    project_dir: &Path,
    package_hint: &str,
    project_hint: &str,
    request: &VersionChangeRequest,
    confirmed: bool,
) -> Result<VersionChange> {
    let current = resolve_project_version(project_dir, package_hint, project_hint)?;
    let current_parsed = Version::parse(&current.version).map_err(|error| {
        CoreError::Validation(format!(
            "Aktuelle Version '{}' in '{}' ist ungültig: {error}",
            current.version,
            current.manifest_path.display()
        ))
    })?;
    let target = request.target_version(&current_parsed)?;
    if target == current_parsed {
        return Err(CoreError::Validation(format!(
            "Die neue Version {target} entspricht bereits der aktuellen Version"
        )));
    }
    if !confirmed {
        return Err(CoreError::Validation(
            "Versionsänderung wurde nicht bestätigt; es wurden keine Dateien verändert".to_owned(),
        ));
    }

    let original = std::fs::read_to_string(&current.manifest_path).map_err(|error| {
        CoreError::Filesystem(format!(
            "Cargo.toml '{}' kann nicht gelesen werden: {error}",
            current.manifest_path.display()
        ))
    })?;
    let mut document: toml_edit::DocumentMut = original.parse().map_err(|error| {
        CoreError::Config(format!(
            "Cargo.toml '{}' kann nicht bearbeitet werden: {error}",
            current.manifest_path.display()
        ))
    })?;
    set_version_in_document(&mut document, current.source, &target.to_string())?;
    let updated = document.to_string();
    write_atomic(&current.manifest_path, &updated)?;

    let lock_path = current.workspace_root.join("Cargo.lock");
    let mut lockfile_path = None;
    let mut lockfile_updated = false;
    if lock_path.is_file() {
        let lock_backup = std::fs::read(&lock_path).ok();
        match update_lockfile(&current.workspace_root) {
            Ok(()) => {
                lockfile_path = Some(lock_path);
                lockfile_updated = true;
            }
            Err(error) => {
                // Änderung an der Cargo.toml zurücknehmen, damit Manifest und
                // Cargo.lock nicht auseinanderlaufen.
                let _ = write_atomic(&current.manifest_path, &original);
                if let Some(backup) = lock_backup {
                    let _ = std::fs::write(&lock_path, backup);
                }
                return Err(CoreError::Process(format!(
                    "Cargo.lock konnte nach der Versionsänderung nicht aktualisiert werden: \
                     {error}. Die Änderung an '{}' wurde zurückgenommen.",
                    current.manifest_path.display()
                )));
            }
        }
    }

    Ok(VersionChange {
        previous: current.version,
        new: target.to_string(),
        manifest_path: current.manifest_path,
        source: current.source,
        lockfile_path,
        lockfile_updated,
    })
}

fn set_version_in_document(
    document: &mut toml_edit::DocumentMut,
    source: VersionSource,
    new_version: &str,
) -> Result<()> {
    let item = match source {
        VersionSource::Package => document
            .get_mut("package")
            .and_then(|item| item.as_table_mut())
            .and_then(|table| table.get_mut("version")),
        VersionSource::Workspace => document
            .get_mut("workspace")
            .and_then(|item| item.as_table_mut())
            .and_then(|table| table.get_mut("package"))
            .and_then(|item| item.as_table_mut())
            .and_then(|table| table.get_mut("version")),
    };
    let Some(item) = item else {
        return Err(CoreError::Config(match source {
            VersionSource::Package => "Feld package.version fehlt in Cargo.toml".to_owned(),
            VersionSource::Workspace => {
                "Feld workspace.package.version fehlt in Cargo.toml".to_owned()
            }
        }));
    };
    // Wert ersetzen, aber Dekoration (Einrückung, Zeilenkommentar) erhalten.
    let decor = item
        .as_value()
        .map(|value| value.decor().clone())
        .ok_or_else(|| {
            CoreError::Config("Version in Cargo.toml ist kein Zeichenkettenwert".to_owned())
        })?;
    let mut value = toml_edit::Value::from(new_version);
    *value.decor_mut() = decor;
    *item = toml_edit::Item::Value(value);
    Ok(())
}

fn update_lockfile(workspace_root: &Path) -> std::result::Result<(), String> {
    let manifest = workspace_root.join("Cargo.toml");
    let manifest_text = manifest.to_string_lossy().into_owned();
    let base_args = [
        "update",
        "--workspace",
        "--manifest-path",
        manifest_text.as_str(),
    ];
    let offline_error = match run_cargo(workspace_root, &base_args, true) {
        Ok(()) => return Ok(()),
        Err(error) => error,
    };
    // Offline kann z. B. bei nicht mehr vorhandenem Registry-Cache scheitern;
    // dann wird Cargo regulär (mit Netzwerkzugriff) versucht.
    match run_cargo(workspace_root, &base_args, false) {
        Ok(()) => Ok(()),
        Err(online_error) => {
            if online_error.trim().is_empty() {
                Err(offline_error)
            } else {
                Err(online_error)
            }
        }
    }
}

fn run_cargo(
    workspace_root: &Path,
    args: &[&str],
    offline: bool,
) -> std::result::Result<(), String> {
    let mut command = Command::new(cargo_program());
    command
        .args(args)
        .current_dir(workspace_root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if offline {
        command.arg("--offline");
    }
    configure_hidden_console(&mut command);
    let output = command
        .output()
        .map_err(|error| format!("Cargo konnte nicht gestartet werden: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if !stderr.is_empty() {
        Err(stderr)
    } else if !stdout.is_empty() {
        Err(stdout)
    } else {
        Err(format!("Cargo endete mit Status {}", output.status))
    }
}

fn write_atomic(path: &Path, content: &str) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("Cargo.toml");
    let temp = parent.join(format!(".{file_name}.rustbuilder-tmp"));
    std::fs::write(&temp, content).map_err(|error| {
        CoreError::Filesystem(format!(
            "Temporäre Datei '{}' kann nicht geschrieben werden: {error}",
            temp.display()
        ))
    })?;
    std::fs::rename(&temp, path).map_err(|error| {
        let _ = std::fs::remove_file(&temp);
        CoreError::Filesystem(format!(
            "Datei '{}' kann nicht geschrieben werden: {error}",
            path.display()
        ))
    })
}

/// Liefert die vierteilige Windows-Version (`major.minor.patch.0`).
pub fn windows_version(version: &Version) -> String {
    format!("{}.{}.{}.0", version.major, version.minor, version.patch)
}

/// Ermittelt die Architekturbezeichnung aus einem Ziel-Triple.
pub fn architecture_for_target(target: &str) -> String {
    let target = target.trim();
    if target.is_empty() {
        return match std::env::consts::ARCH {
            "x86_64" => "x64".to_owned(),
            "aarch64" => "arm64".to_owned(),
            "x86" => "x86".to_owned(),
            other => other.to_owned(),
        };
    }
    if target.contains("x86_64") {
        "x64".to_owned()
    } else if target.contains("aarch64") {
        "arm64".to_owned()
    } else if target.starts_with("i686") || target.starts_with("i586") {
        "x86".to_owned()
    } else {
        target.to_owned()
    }
}

/// Ersetzt die unterstützten Platzhalter in einer Vorlage.
///
/// Unterstützt werden `{project}`, `{version}`, `{target}` und
/// `{architecture}`. Unbekannte Platzhalter bleiben unverändert.
pub fn render_template(template: &str, project: &str, version: &str, target: &str) -> String {
    template
        .replace("{project}", project)
        .replace("{version}", version)
        .replace("{target}", target)
        .replace("{architecture}", &architecture_for_target(target))
}

/// Vergleicht die lokale Version mit einer veröffentlichten Version.
pub fn compare_versions(local: &Version, published: &Version) -> std::cmp::Ordering {
    local.cmp(published)
}

/// Sucht den Abschnitt einer Version in einer `CHANGELOG.md`.
///
/// Erkannt werden Überschriften (z. B. `## [1.2.0] - 2026-01-01` oder
/// `## 1.2.0`), die die Versionsnummer enthalten. Der Abschnitt endet vor der
/// nächsten Überschrift gleicher oder höherer Ebene.
pub fn changelog_section(changelog: &str, version: &Version) -> Option<String> {
    let version_text = version.to_string();
    let lines: Vec<&str> = changelog.lines().collect();
    let mut start_index = None;
    let mut heading_level = 0usize;
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if !trimmed.starts_with('#') {
            continue;
        }
        let level = trimmed.chars().take_while(|c| *c == '#').count();
        let title = trimmed[level..].trim();
        if title.contains(&version_text) {
            start_index = Some(index);
            heading_level = level;
            break;
        }
    }
    let start = start_index?;
    let mut end = lines.len();
    for (index, line) in lines.iter().enumerate().skip(start + 1) {
        let trimmed = line.trim_start();
        if !trimmed.starts_with('#') {
            continue;
        }
        let level = trimmed.chars().take_while(|c| *c == '#').count();
        if level <= heading_level {
            end = index;
            break;
        }
    }
    let section = lines[start..end].join("\n").trim().to_owned();
    if section.is_empty() {
        None
    } else {
        Some(section)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::read_project_version;

    #[test]
    fn parses_version_with_optional_v_prefix() {
        assert_eq!(parse_version("1.2.3").unwrap(), Version::new(1, 2, 3));
        assert_eq!(parse_version("v1.2.3").unwrap(), Version::new(1, 2, 3));
        assert!(parse_version("ungültig").is_err());
    }

    #[test]
    fn formats_windows_version() {
        let version = parse_version("1.2.0").unwrap();
        assert_eq!(windows_version(&version), "1.2.0.0");
    }

    #[test]
    fn replaces_placeholders() {
        let rendered = render_template(
            "DiskSize-{version}-{target}-{architecture}-{project}.zip",
            "DiskSize",
            "1.2.0",
            "x86_64-pc-windows-msvc",
        );
        assert_eq!(
            rendered,
            "DiskSize-1.2.0-x86_64-pc-windows-msvc-x64-DiskSize.zip"
        );
        assert_eq!(architecture_for_target("aarch64-pc-windows-msvc"), "arm64");
    }

    #[test]
    fn compares_versions() {
        let local = parse_version("1.2.0").unwrap();
        let published = parse_version("v1.2.0").unwrap();
        assert_eq!(
            compare_versions(&local, &published),
            std::cmp::Ordering::Equal
        );
        assert_eq!(
            compare_versions(&parse_version("1.3.0").unwrap(), &published),
            std::cmp::Ordering::Greater
        );
    }

    fn write_simple_project(dir: &Path, version: &str) {
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            format!(
                "# Kommentar bleibt erhalten\n[package]\nname = \"demo\"\nversion = \"{version}\" # inline\nedition = \"2021\"\n\n[dependencies]\n"
            ),
        )
        .unwrap();
        std::fs::write(dir.join("src/lib.rs"), "pub fn demo() {}\n").unwrap();
    }

    #[test]
    fn bump_patch_minor_major_and_manual_version() {
        let current = Version::new(1, 2, 0);
        assert_eq!(
            VersionChangeRequest::Patch
                .target_version(&current)
                .unwrap(),
            Version::new(1, 2, 1)
        );
        assert_eq!(
            VersionChangeRequest::Minor
                .target_version(&current)
                .unwrap(),
            Version::new(1, 3, 0)
        );
        assert_eq!(
            VersionChangeRequest::Major
                .target_version(&current)
                .unwrap(),
            Version::new(2, 0, 0)
        );
        assert_eq!(
            VersionChangeRequest::Set("1.4.0".to_owned())
                .target_version(&current)
                .unwrap(),
            Version::new(1, 4, 0)
        );
        assert_eq!(
            VersionChangeRequest::Set("2.0.0-beta.1".to_owned())
                .target_version(&current)
                .unwrap(),
            Version::parse("2.0.0-beta.1").unwrap()
        );
    }

    #[test]
    fn rejects_invalid_manual_versions() {
        let current = Version::new(1, 2, 0);
        for invalid in ["", "   ", "1.2", "abc", "1.2.3.4", "v1.2.0", "1.2.x"] {
            assert!(
                VersionChangeRequest::Set(invalid.to_owned())
                    .target_version(&current)
                    .is_err(),
                "'{invalid}' muss abgewiesen werden"
            );
        }
    }

    #[test]
    fn cancelled_confirmation_changes_no_files() {
        let dir = tempfile::tempdir().unwrap();
        write_simple_project(dir.path(), "1.2.0");
        let before = std::fs::read_to_string(dir.path().join("Cargo.toml")).unwrap();
        let error =
            change_project_version(dir.path(), "", "demo", &VersionChangeRequest::Minor, false)
                .unwrap_err();
        assert!(error.to_string().contains("nicht bestätigt"));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("Cargo.toml")).unwrap(),
            before
        );
        assert!(!dir.path().join("Cargo.lock").exists());
    }

    #[test]
    fn changes_package_manifest_and_preserves_comments() {
        let dir = tempfile::tempdir().unwrap();
        write_simple_project(dir.path(), "1.2.0");
        let change =
            change_project_version(dir.path(), "", "demo", &VersionChangeRequest::Patch, true)
                .unwrap();
        assert_eq!(change.previous, "1.2.0");
        assert_eq!(change.new, "1.2.1");
        assert_eq!(change.source, VersionSource::Package);
        assert_eq!(change.manifest_path, dir.path().join("Cargo.toml"));
        let content = std::fs::read_to_string(dir.path().join("Cargo.toml")).unwrap();
        assert!(content.contains("# Kommentar bleibt erhalten"));
        assert!(content.contains("version = \"1.2.1\" # inline"));
        assert!(content.contains("[dependencies]"));
        assert_eq!(
            read_project_version(dir.path(), "", "demo").unwrap(),
            "1.2.1"
        );
    }

    #[test]
    fn manual_change_rejects_invalid_and_unchanged_version() {
        let dir = tempfile::tempdir().unwrap();
        write_simple_project(dir.path(), "1.2.0");
        let before = std::fs::read_to_string(dir.path().join("Cargo.toml")).unwrap();
        assert!(
            change_project_version(
                dir.path(),
                "",
                "demo",
                &VersionChangeRequest::Set("kein-semver".to_owned()),
                true,
            )
            .is_err()
        );
        assert!(
            change_project_version(
                dir.path(),
                "",
                "demo",
                &VersionChangeRequest::Set("1.2.0".to_owned()),
                true,
            )
            .is_err()
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("Cargo.toml")).unwrap(),
            before
        );
    }

    #[test]
    fn applies_valid_manual_version() {
        let dir = tempfile::tempdir().unwrap();
        write_simple_project(dir.path(), "1.2.0");
        let change = change_project_version(
            dir.path(),
            "",
            "demo",
            &VersionChangeRequest::Set("1.9.0".to_owned()),
            true,
        )
        .unwrap();
        assert_eq!(change.previous, "1.2.0");
        assert_eq!(change.new, "1.9.0");
        assert_eq!(
            read_project_version(dir.path(), "", "demo").unwrap(),
            "1.9.0"
        );
        let content = std::fs::read_to_string(dir.path().join("Cargo.toml")).unwrap();
        assert!(content.contains("version = \"1.9.0\""));
    }

    #[test]
    fn changes_workspace_manifest_for_inherited_version() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("crates/app/src")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/app\"]\nresolver = \"2\"\n\n[workspace.package]\n# Workspace-Version\nversion = \"2.5.0\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("crates/app/Cargo.toml"),
            "[package]\nname = \"app\"\nversion.workspace = true\nedition = \"2021\"\n",
        )
        .unwrap();
        std::fs::write(root.join("crates/app/src/main.rs"), "fn main() {}\n").unwrap();

        let info = resolve_project_version(&root.join("crates/app"), "", "app").unwrap();
        assert_eq!(info.version, "2.5.0");
        assert_eq!(info.source, VersionSource::Workspace);
        assert_eq!(info.manifest_path, root.join("Cargo.toml"));

        let change = change_project_version(
            &root.join("crates/app"),
            "",
            "app",
            &VersionChangeRequest::Major,
            true,
        )
        .unwrap();
        assert_eq!(change.new, "3.0.0");
        assert_eq!(change.manifest_path, root.join("Cargo.toml"));
        let root_content = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
        assert!(root_content.contains("version = \"3.0.0\""));
        assert!(root_content.contains("# Workspace-Version"));
        let member_content = std::fs::read_to_string(root.join("crates/app/Cargo.toml")).unwrap();
        assert!(member_content.contains("version.workspace = true"));
        assert_eq!(
            read_project_version(&root.join("crates/app"), "", "app").unwrap(),
            "3.0.0"
        );
    }

    #[test]
    fn updates_existing_lockfile_consistently() {
        let dir = tempfile::tempdir().unwrap();
        write_simple_project(dir.path(), "1.2.0");
        let status = Command::new(cargo_program())
            .args(["generate-lockfile", "--offline"])
            .current_dir(dir.path())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "Lockfile konnte nicht erzeugt werden");
        let lock_before = std::fs::read_to_string(dir.path().join("Cargo.lock")).unwrap();
        assert!(lock_before.contains("version = \"1.2.0\""));

        let change =
            change_project_version(dir.path(), "", "demo", &VersionChangeRequest::Minor, true)
                .unwrap();
        assert_eq!(change.new, "1.3.0");
        assert!(change.lockfile_updated);
        assert_eq!(
            change.lockfile_path.as_deref(),
            Some(dir.path().join("Cargo.lock").as_path())
        );
        let lock_after = std::fs::read_to_string(dir.path().join("Cargo.lock")).unwrap();
        assert!(lock_after.contains("name = \"demo\""));
        assert!(lock_after.contains("version = \"1.3.0\""));
        assert!(!lock_after.contains("version = \"1.2.0\""));
    }

    #[test]
    fn extracts_changelog_section() {
        let changelog = "# Changelog\n\n## [1.2.0] - 2026-01-01\n\n- Neues Feature\n- Fehler behoben\n\n### Details\n- Unterpunkt\n\n## [1.1.0] - 2025-12-01\n\n- Alt\n";
        let version = parse_version("1.2.0").unwrap();
        let section = changelog_section(changelog, &version).unwrap();
        assert!(section.starts_with("## [1.2.0]"));
        assert!(section.contains("Neues Feature"));
        assert!(section.contains("Unterpunkt"));
        assert!(!section.contains("1.1.0"));
        assert!(changelog_section(changelog, &parse_version("9.9.9").unwrap()).is_none());
    }
}
