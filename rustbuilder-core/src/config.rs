//! Projekt- und Anwendungskonfiguration.
//!
//! Die Projektkonfiguration liegt als `rustbuilder.toml` im Repository.
//! Globale Einstellungen (Release-Verzeichnis, Projektliste, Theme) werden im
//! Benutzer-Konfigurationsverzeichnis gespeichert. GitHub-Tokens werden
//! ausschließlich in der Windows-Anmeldeinformationsverwaltung oder einer
//! Umgebungsvariable verwaltet und nie in Dateien geschrieben.

use rust_core_error::{CoreError, Result};
use rust_core_platform::directories;
use rust_core_security::credentials;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

pub const APP_NAME: &str = "RustBuilder";
pub const PROJECT_CONFIG_FILE: &str = "rustbuilder.toml";
pub const CREDENTIAL_SERVICE: &str = "RustBuilder";
pub const GITHUB_TOKEN_ACCOUNT: &str = "github-token";
pub const DEFAULT_GITHUB_TOKEN_ENV: &str = "RUSTBUILDER_GITHUB_TOKEN";

/// Dateimodus für die Veröffentlichung.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FileMode {
    /// Datei wird nicht veröffentlicht.
    None,
    /// Datei wird einzeln hochgeladen.
    Upload,
    /// Datei wird nur in das ZIP-Archiv aufgenommen.
    Zip,
    /// Datei wird einzeln und im ZIP-Archiv veröffentlicht.
    #[default]
    Both,
}

impl FileMode {
    pub const ALL: [FileMode; 4] = [
        FileMode::None,
        FileMode::Upload,
        FileMode::Zip,
        FileMode::Both,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FileMode::None => "Nicht veröffentlichen",
            FileMode::Upload => "Einzeln hochladen",
            FileMode::Zip => "Nur im ZIP",
            FileMode::Both => "Einzeln + ZIP",
        }
    }

    pub fn is_upload(self) -> bool {
        matches!(self, FileMode::Upload | FileMode::Both)
    }

    pub fn is_zip(self) -> bool {
        matches!(self, FileMode::Zip | FileMode::Both)
    }

    pub fn is_published(self) -> bool {
        !matches!(self, FileMode::None)
    }

    /// Wirksamer Modus, wenn die ZIP-Erstellung ausgeschaltet ist.
    ///
    /// Ohne ZIP werden reine ZIP-Dateien (`Zip`) ignoriert und
    /// `Both` verhält sich wie `Upload` (nur einzeln).
    pub fn effective(self, zip_enabled: bool) -> Option<Self> {
        match (self, zip_enabled) {
            (FileMode::None, _) => None,
            (FileMode::Zip, false) => None,
            (FileMode::Both, false) => Some(FileMode::Upload),
            (mode, _) => Some(mode),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProjectSection {
    pub name: String,
}

/// Ein ausführbares Build-Ziel aus Cargo-Paket und Binary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct BuildTarget {
    /// Cargo-Paket, zu dem das Binary gehört (leer nicht erlaubt).
    pub package: String,
    /// Name des ausführbaren Ziels im Paket.
    pub bin: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BuildSection {
    /// Zu bauendes Cargo-Paket (leer bei Einzelpaket-Projekten).
    pub package: String,
    /// Ausführbares Ziel (leer, wenn das Paket genau ein Binary hat).
    pub bin: String,
    /// Mehrere ausführbare Ziele desselben Pakets. Ist die Liste nicht leer,
    /// hat sie Vorrang vor `bin`; alle aufgeführten Binaries werden gebaut
    /// und gemeinsam veröffentlicht.
    pub bins: Vec<String>,
    /// Mehrere ausführbare Ziele auch über Workspace-Pakete hinweg.
    /// Ist die Liste nicht leer, hat sie Vorrang vor `bins` und `bin`.
    pub targets: Vec<BuildTarget>,
    pub profile: String,
    /// Ziel-Triple; leer bedeutet Host-Target.
    pub target: String,
}

impl Default for BuildSection {
    fn default() -> Self {
        Self {
            package: String::new(),
            bin: String::new(),
            bins: Vec::new(),
            targets: Vec::new(),
            profile: "release".to_owned(),
            target: "x86_64-pc-windows-msvc".to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WindowsSection {
    pub product_name: String,
    pub file_description: String,
    pub company_name: String,
    pub copyright: String,
    /// Pfad relativ zum Projektverzeichnis.
    pub icon: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ReleaseFile {
    pub source: String,
    pub destination: String,
    pub mode: FileMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReleaseSection {
    pub zip: bool,
    pub zip_name: String,
    /// Veröffentlichungsmodus der erzeugten EXE.
    pub exe_mode: FileMode,
    pub files: Vec<ReleaseFile>,
}

impl Default for ReleaseSection {
    fn default() -> Self {
        Self {
            zip: true,
            zip_name: "{project}-{version}-{target}.zip".to_owned(),
            exe_mode: FileMode::Both,
            files: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GithubSection {
    pub enabled: bool,
    pub repository: String,
    pub tag_name: String,
    pub name: String,
    /// Optionaler voreingestellter Release-Text; kann in der GUI bearbeitet werden.
    pub body: String,
    pub draft: bool,
    pub prerelease: bool,
    pub make_latest: bool,
    pub target_commitish: String,
}

impl Default for GithubSection {
    fn default() -> Self {
        Self {
            enabled: false,
            repository: String::new(),
            tag_name: "v{version}".to_owned(),
            name: "{project} v{version}".to_owned(),
            body: String::new(),
            draft: false,
            prerelease: false,
            make_latest: true,
            target_commitish: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProjectConfig {
    pub project: ProjectSection,
    pub build: BuildSection,
    pub windows: WindowsSection,
    pub release: ReleaseSection,
    pub github: GithubSection,
}

impl ProjectConfig {
    pub fn config_path(project_dir: &Path) -> PathBuf {
        project_dir.join(PROJECT_CONFIG_FILE)
    }

    pub fn exists(project_dir: &Path) -> bool {
        Self::config_path(project_dir).is_file()
    }

    pub fn load(path: &Path) -> Result<Self> {
        rust_core_config::load_toml(path)
    }

    pub fn load_from_project(project_dir: &Path) -> Result<Self> {
        let path = Self::config_path(project_dir);
        if !path.is_file() {
            return Err(CoreError::Config(format!(
                "Projektkonfiguration '{}' existiert nicht",
                path.display()
            )));
        }
        Self::load(&path)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        rust_core_config::save_toml(path, self)
    }

    pub fn save_to_project(&self, project_dir: &Path) -> Result<()> {
        self.save(&Self::config_path(project_dir))
    }

    /// Erstellt eine sinnvolle Startkonfiguration für ein neu hinzugefügtes Projekt.
    pub fn starter(project_dir: &Path, package: &str, bin: &str) -> Self {
        let name = project_dir
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("Projekt")
            .to_owned();
        let mut config = Self::default();
        config.project.name = name.clone();
        config.build.package = package.to_owned();
        config.build.bin = bin.to_owned();
        config.windows.product_name = name.clone();
        config.release.zip_name = "{project}-{version}-{target}.zip".to_owned();
        for (file_name, mode) in [
            ("README.md", FileMode::Zip),
            ("LICENSE", FileMode::Both),
            ("CHANGELOG.md", FileMode::Upload),
        ] {
            if project_dir.join(file_name).is_file() {
                config.release.files.push(ReleaseFile {
                    source: file_name.to_owned(),
                    destination: file_name.to_owned(),
                    mode,
                });
            }
        }
        if project_dir.join("assets/app.ico").is_file() {
            config.windows.icon = "assets/app.ico".to_owned();
        }
        config
    }

    /// Prüft die Konfiguration für einen Release-Build und liefert alle
    /// gefundenen Probleme als verständliche Meldungen.
    pub fn validate(&self, project_dir: &Path) -> Vec<String> {
        let mut issues = Vec::new();
        if self.project.name.trim().is_empty() {
            issues.push("project.name fehlt".to_owned());
        } else if has_path_separator(&self.project.name) || self.project.name.contains("..") {
            issues.push("project.name enthält unzulässige Pfadzeichen".to_owned());
        }
        if self.build.profile.trim() != "release" {
            issues.push("build.profile muss 'release' sein".to_owned());
        }
        let target = self.build.target.trim();
        if !target.is_empty() && !target.contains("windows") {
            issues.push(format!(
                "build.target '{target}' wird nicht unterstützt (nur Windows-Ziele)"
            ));
        }
        let mut seen_bins = HashSet::new();
        for (index, bin) in self.build.bins.iter().enumerate() {
            let name = bin.trim();
            if name.is_empty() {
                issues.push(format!("build.bins[{}]: Name fehlt", index + 1));
            } else if !seen_bins.insert(name) {
                issues.push(format!("build.bins: '{name}' ist doppelt eingetragen"));
            }
        }
        let mut seen_targets = HashSet::new();
        let mut seen_target_bins = HashSet::new();
        for (index, target) in self.build.targets.iter().enumerate() {
            let package = target.package.trim();
            let bin = target.bin.trim();
            let label = format!("build.targets[{}]", index + 1);
            if package.is_empty() {
                issues.push(format!("{label}: package fehlt"));
            }
            if bin.is_empty() {
                issues.push(format!("{label}: bin fehlt"));
            }
            if package.is_empty() || bin.is_empty() {
                continue;
            }
            if !seen_targets.insert((package.to_owned(), bin.to_owned())) {
                issues.push(format!(
                    "build.targets: '{package}/{bin}' ist doppelt eingetragen"
                ));
            } else if !seen_target_bins.insert(bin.to_lowercase()) {
                issues.push(format!(
                    "build.targets: Binary '{bin}' ist mehrfach eingetragen (EXE-Namen müssen eindeutig sein)"
                ));
            }
        }
        // Windows-Metadaten (Produktname, Beschreibung, Hersteller, Copyright,
        // Icon) sind optional. Fehlende oder ungültige Angaben werden nicht
        // als blockierende Fehler gemeldet, sondern über `windows_hints`.
        if self.release.zip && self.release.zip_name.trim().is_empty() {
            issues.push("release.zip_name fehlt (release.zip ist aktiviert)".to_owned());
        }
        if !self.release.zip_name.trim().is_empty()
            && !is_safe_relative_path(self.release.zip_name.trim())
        {
            issues.push("release.zip_name enthält unzulässige Pfadzeichen".to_owned());
        }
        for (index, file) in self.release.files.iter().enumerate() {
            let label = if file.source.trim().is_empty() {
                format!("release.files[{}]", index + 1)
            } else {
                format!("release.files[{}] ({})", index + 1, file.source)
            };
            if file.source.trim().is_empty() {
                issues.push(format!("{label}: source fehlt"));
            } else if !is_safe_relative_path(file.source.trim()) {
                issues.push(format!("{label}: source muss ein relativer Pfad sein"));
            } else if file.mode.effective(self.release.zip).is_some()
                && !project_dir.join(file.source.trim()).is_file()
            {
                issues.push(format!("{label}: Quelldatei nicht gefunden"));
            }
            let destination = file.destination.trim();
            if !destination.is_empty() && !is_safe_relative_path(destination) {
                issues.push(format!("{label}: destination muss ein relativer Pfad sein"));
            }
        }
        if self.github.enabled {
            if !is_valid_repository(&self.github.repository) {
                issues.push("github.repository muss die Form 'owner/repo' haben".to_owned());
            }
            if self.github.tag_name.trim().is_empty() {
                issues.push("github.tag_name fehlt".to_owned());
            }
            if self.github.name.trim().is_empty() {
                issues.push("github.name fehlt".to_owned());
            }
        }
        issues
    }

    pub fn is_complete(&self, project_dir: &Path) -> bool {
        self.validate(project_dir).is_empty()
    }

    /// Optionale, nicht blockierende Hinweise zu fehlenden oder ungültigen
    /// Windows-Dateiinformationen.
    pub fn windows_hints(&self, project_dir: &Path) -> Vec<String> {
        crate::metadata::windows_hints(project_dir, &self.windows)
    }

    pub fn render_zip_name(&self, project: &str, version: &str, target: &str) -> String {
        let template = if self.release.zip_name.trim().is_empty() {
            "{project}-{version}-{target}.zip"
        } else {
            self.release.zip_name.trim()
        };
        crate::version::render_template(template, project, version, target)
    }

    pub fn render_tag_name(&self, project: &str, version: &str, target: &str) -> String {
        let template = if self.github.tag_name.trim().is_empty() {
            "v{version}"
        } else {
            self.github.tag_name.trim()
        };
        crate::version::render_template(template, project, version, target)
    }

    pub fn render_release_name(&self, project: &str, version: &str, target: &str) -> String {
        let template = if self.github.name.trim().is_empty() {
            "{project} v{version}"
        } else {
            self.github.name.trim()
        };
        crate::version::render_template(template, project, version, target)
    }
}

pub fn is_safe_relative_path(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return false;
    }
    let path = Path::new(trimmed);
    if path.is_absolute() {
        return false;
    }
    path.components()
        .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
}

pub fn is_valid_repository(repository: &str) -> bool {
    let trimmed = repository.trim();
    let Some((owner, name)) = trimmed.split_once('/') else {
        return false;
    };
    !owner.is_empty()
        && !name.is_empty()
        && !name.contains('/')
        && !owner.chars().any(char::is_whitespace)
        && !name.chars().any(char::is_whitespace)
}

pub fn has_path_separator(value: &str) -> bool {
    value.contains('/') || value.contains('\\')
}

/// Theme-Auswahl der Anwendung.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub fn label(self) -> &'static str {
        match self {
            ThemeMode::System => "System",
            ThemeMode::Light => "Hell",
            ThemeMode::Dark => "Dunkel",
        }
    }
}

/// Globale RustBuilder-Einstellungen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub release_root: String,
    pub theme: ThemeMode,
    pub projects: Vec<String>,
    pub check_on_startup: bool,
    pub github_token_env: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            release_root: r"D:\RustBuild".to_owned(),
            theme: ThemeMode::System,
            projects: Vec::new(),
            check_on_startup: true,
            github_token_env: DEFAULT_GITHUB_TOKEN_ENV.to_owned(),
        }
    }
}

impl AppSettings {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.is_file() {
            return Ok(Self::default());
        }
        rust_core_config::load_toml(path)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        rust_core_config::save_toml(path, self)
    }

    pub fn add_project(&mut self, project_dir: &Path) -> bool {
        let normalized = normalize_project_path(project_dir);
        if self
            .projects
            .iter()
            .any(|existing| same_path(existing, &normalized))
        {
            return false;
        }
        self.projects.push(normalized);
        true
    }

    pub fn remove_project(&mut self, project_dir: &Path) -> bool {
        let normalized = normalize_project_path(project_dir);
        let before = self.projects.len();
        self.projects
            .retain(|existing| !same_path(existing, &normalized));
        self.projects.len() != before
    }
}

pub fn normalize_project_path(path: &Path) -> String {
    let absolute = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let text = absolute.to_string_lossy().into_owned();
    #[cfg(windows)]
    {
        text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
    }
    #[cfg(not(windows))]
    {
        text
    }
}

pub fn same_path(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// Benutzer-Konfigurationsverzeichnis von RustBuilder.
/// Trägt `rustbuilder.toml` in eine bereits vorhandene `.gitignore` im
/// Projektverzeichnis ein. Eine fehlende `.gitignore` wird nicht angelegt.
///
/// Liefert `true`, wenn die Datei geändert wurde.
pub fn ensure_project_config_ignored(project_dir: &Path) -> Result<bool> {
    let path = project_dir.join(".gitignore");
    if !path.is_file() {
        return Ok(false);
    }
    let content = std::fs::read_to_string(&path).map_err(|error| {
        CoreError::Filesystem(format!(
            "'.gitignore' kann nicht gelesen werden ({}): {error}",
            path.display()
        ))
    })?;
    let already_listed = content.lines().any(|line| {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return false;
        }
        let normalized = line.trim_start_matches(['/', '\\']).trim_end_matches('/');
        normalized.eq_ignore_ascii_case(PROJECT_CONFIG_FILE)
    });
    if already_listed {
        return Ok(false);
    }
    let newline = if content.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut updated = content;
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push_str(newline);
    }
    updated.push_str(PROJECT_CONFIG_FILE);
    updated.push_str(newline);
    std::fs::write(&path, updated).map_err(|error| {
        CoreError::Filesystem(format!(
            "'.gitignore' kann nicht geschrieben werden ({}): {error}",
            path.display()
        ))
    })?;
    Ok(true)
}

pub fn config_dir() -> PathBuf {
    directories::config_dir(APP_NAME)
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(".rustbuilder")
        })
}

pub fn settings_path() -> PathBuf {
    config_dir().join("settings.toml")
}

pub fn log_dir() -> PathBuf {
    config_dir().join("logs")
}

pub fn log_file() -> PathBuf {
    log_dir().join("rustbuilder.log")
}

/// Lädt die globalen Einstellungen; bei Fehlern werden Standardwerte genutzt.
pub fn load_or_default_settings() -> (AppSettings, Option<String>) {
    let path = settings_path();
    match AppSettings::load(&path) {
        Ok(settings) => (settings, None),
        Err(error) => (AppSettings::default(), Some(error.to_string())),
    }
}

/// Speichert einen GitHub-Token in der Windows-Anmeldeinformationsverwaltung.
pub fn store_github_token(token: &str) -> Result<()> {
    let token = token.trim();
    if token.is_empty() {
        return Err(CoreError::Validation(
            "GitHub-Token darf nicht leer sein".to_owned(),
        ));
    }
    credentials::store_secret(CREDENTIAL_SERVICE, GITHUB_TOKEN_ACCOUNT, token)
}

/// Löscht den gespeicherten GitHub-Token.
pub fn delete_github_token() -> Result<()> {
    credentials::delete_secret(CREDENTIAL_SERVICE, GITHUB_TOKEN_ACCOUNT)
}

/// Lädt den GitHub-Token aus der Anmeldeinformationsverwaltung oder alternativ
/// aus einer Umgebungsvariable.
pub fn load_github_token(env_name: &str) -> Option<String> {
    if let Ok(Some(token)) = credentials::load_secret(CREDENTIAL_SERVICE, GITHUB_TOKEN_ACCOUNT) {
        let token = token.trim().to_owned();
        if !token.is_empty() {
            return Some(token);
        }
    }
    let env_name = if env_name.trim().is_empty() {
        DEFAULT_GITHUB_TOKEN_ENV
    } else {
        env_name.trim()
    };
    credentials::load_secret_from_env(env_name)
        .or_else(|| credentials::load_secret_from_env("GITHUB_TOKEN"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_documented_example_configuration() {
        let example = r#"
[project]
name = "DiskSize"

[build]
package = "disksize-gui"
profile = "release"
target = "x86_64-pc-windows-msvc"

[windows]
product_name = "DiskSize"
file_description = "Verzeichnisgrößen ermitteln"
company_name = "Eigener Hersteller"
copyright = "Copyright 2026"
icon = "assets/app.ico"

[release]
zip = true
zip_name = "DiskSize-{version}-windows-x64.zip"

[[release.files]]
source = "README.md"
destination = "README.md"
mode = "zip"

[[release.files]]
source = "LICENSE"
destination = "LICENSE"
mode = "both"

[[release.files]]
source = "CHANGELOG.md"
destination = "CHANGELOG.md"
mode = "upload"

[github]
enabled = true
repository = "wiederda/DiskSize"
tag_name = "v{version}"
name = "DiskSize v{version}"
draft = false
prerelease = false
make_latest = true
"#;
        let config: ProjectConfig = toml::from_str(example).unwrap();
        assert_eq!(config.project.name, "DiskSize");
        assert_eq!(config.build.package, "disksize-gui");
        assert_eq!(config.build.target, "x86_64-pc-windows-msvc");
        assert_eq!(config.windows.copyright, "Copyright 2026");
        assert!(config.release.zip);
        assert_eq!(config.release.files.len(), 3);
        assert_eq!(config.release.files[0].mode, FileMode::Zip);
        assert_eq!(config.release.files[1].mode, FileMode::Both);
        assert_eq!(config.release.files[2].mode, FileMode::Upload);
        assert!(config.github.enabled);
        assert_eq!(config.github.repository, "wiederda/DiskSize");
        assert_eq!(config.release.exe_mode, FileMode::Both);
    }

    #[test]
    fn saves_and_loads_project_configuration() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("README.md"), "readme").unwrap();
        std::fs::create_dir_all(directory.path().join("assets")).unwrap();
        std::fs::write(directory.path().join("assets/app.ico"), [0u8, 1, 2]).unwrap();
        let mut config = ProjectConfig::starter(directory.path(), "demo", "demo");
        config.build.bins = vec!["demo".to_owned(), "demo-cli".to_owned()];
        config.windows.file_description = "Demo".to_owned();
        config.windows.company_name = "Firma".to_owned();
        config.windows.copyright = "Copyright 2026".to_owned();
        config.save_to_project(directory.path()).unwrap();
        let loaded = ProjectConfig::load_from_project(directory.path()).unwrap();
        assert_eq!(loaded, config);
        assert_eq!(loaded.build.bins, vec!["demo", "demo-cli"]);
        let issues = loaded.validate(directory.path());
        assert!(issues.is_empty(), "unerwartete Probleme: {issues:?}");

        // Doppelte oder leere Einträge in build.bins sind Konfigurationsfehler.
        config.build.bins.push("demo".to_owned());
        config.build.bins.push(String::new());
        let issues = config.validate(directory.path());
        assert!(issues.iter().any(|issue| issue.contains("build.bins")));
    }

    #[test]
    fn saves_and_loads_cross_package_build_targets() {
        let directory = tempfile::tempdir().unwrap();
        let mut config = ProjectConfig::default();
        config.project.name = "ArchiveTool".to_owned();
        config.build.package = "archive".to_owned();
        config.build.targets = vec![
            BuildTarget {
                package: "archive".to_owned(),
                bin: "archive".to_owned(),
            },
            BuildTarget {
                package: "archive-cli".to_owned(),
                bin: "archive-cli".to_owned(),
            },
        ];
        config.save_to_project(directory.path()).unwrap();
        let loaded = ProjectConfig::load_from_project(directory.path()).unwrap();
        assert_eq!(loaded, config);
        assert_eq!(loaded.build.targets.len(), 2);
        assert!(loaded.validate(directory.path()).is_empty());

        let mut invalid = loaded;
        invalid.build.targets.push(BuildTarget {
            package: "archive".to_owned(),
            bin: String::new(),
        });
        let issues = invalid.validate(directory.path());
        assert!(
            issues
                .iter()
                .any(|issue| issue.contains("build.targets[3]"))
        );
        invalid.build.targets = vec![
            BuildTarget {
                package: "archive".to_owned(),
                bin: "archive".to_owned(),
            },
            BuildTarget {
                package: "archive-cli".to_owned(),
                bin: "archive".to_owned(),
            },
        ];
        let issues = invalid.validate(directory.path());
        assert!(issues.iter().any(|issue| issue.contains("mehrfach")));
    }

    #[test]
    fn adds_project_config_to_existing_gitignore_once() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        // Ohne vorhandene .gitignore wird nichts angelegt.
        assert!(!ensure_project_config_ignored(root).unwrap());
        assert!(!root.join(".gitignore").exists());

        std::fs::write(root.join(".gitignore"), "/target\n/dist").unwrap();
        assert!(ensure_project_config_ignored(root).unwrap());
        let text = std::fs::read_to_string(root.join(".gitignore")).unwrap();
        assert_eq!(text, "/target\n/dist\nrustbuilder.toml\n");
        // Bereits eingetragen: keine Änderung.
        assert!(!ensure_project_config_ignored(root).unwrap());
        assert_eq!(
            std::fs::read_to_string(root.join(".gitignore")).unwrap(),
            text
        );

        // Schreibweisen mit führendem Schrägstrich und CRLF werden erkannt.
        std::fs::write(root.join(".gitignore"), "/target\r\n/rustbuilder.toml\r\n").unwrap();
        assert!(!ensure_project_config_ignored(root).unwrap());

        // CRLF bleibt erhalten, fehlender Zeilenumbruch wird ergänzt.
        std::fs::write(root.join(".gitignore"), "/target").unwrap();
        assert!(ensure_project_config_ignored(root).unwrap());
        assert_eq!(
            std::fs::read_to_string(root.join(".gitignore")).unwrap(),
            "/target\nrustbuilder.toml\n"
        );
        std::fs::write(root.join(".gitignore"), "/target\r\n").unwrap();
        assert!(ensure_project_config_ignored(root).unwrap());
        assert_eq!(
            std::fs::read_to_string(root.join(".gitignore")).unwrap(),
            "/target\r\nrustbuilder.toml\r\n"
        );
    }

    #[test]
    fn validates_missing_files_and_invalid_values() {
        let directory = tempfile::tempdir().unwrap();
        let mut config = ProjectConfig::default();
        config.project.name = "Demo".to_owned();
        config.build.profile = "debug".to_owned();
        config.build.target = "x86_64-unknown-linux-gnu".to_owned();
        config.windows.icon = "assets/missing.ico".to_owned();
        config.release.files.push(ReleaseFile {
            source: "missing.txt".to_owned(),
            destination: "missing.txt".to_owned(),
            mode: FileMode::Both,
        });
        config.github.enabled = true;
        config.github.repository = "ungueltig".to_owned();
        let issues = config.validate(directory.path());
        assert!(issues.iter().any(|issue| issue.contains("build.profile")));
        assert!(issues.iter().any(|issue| issue.contains("Windows-Ziele")));
        assert!(!issues.iter().any(|issue| issue.contains("windows.")));
        assert!(
            issues
                .iter()
                .any(|issue| issue.contains("Quelldatei nicht gefunden"))
        );
        assert!(issues.iter().any(|issue| issue.contains("owner/repo")));

        let hints = config.windows_hints(directory.path());
        assert!(
            hints
                .iter()
                .any(|hint| hint.contains("windows.product_name"))
        );
        assert!(hints.iter().any(|hint| hint.contains("windows.icon")));
    }

    #[test]
    fn missing_optional_windows_metadata_does_not_block_validation() {
        let directory = tempfile::tempdir().unwrap();
        let mut config = ProjectConfig::default();
        config.project.name = "Demo".to_owned();
        config.release.zip = false;
        config.release.exe_mode = FileMode::None;
        let issues = config.validate(directory.path());
        assert!(issues.is_empty(), "unerwartete Fehler: {issues:?}");
        let hints = config.windows_hints(directory.path());
        assert_eq!(hints.len(), 5, "erwartete Hinweise: {hints:?}");
    }

    #[test]
    fn each_missing_optional_windows_field_is_only_a_hint() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(directory.path().join("assets")).unwrap();
        std::fs::write(
            directory.path().join("assets/app.ico"),
            [
                0u8, 0, 1, 0, 1, 0, 1, 1, 0, 0, 1, 0, 32, 0, 4, 0, 0, 0, 22, 0, 0, 0,
            ],
        )
        .unwrap();
        let mut base = ProjectConfig::default();
        base.project.name = "Demo".to_owned();
        base.release.zip = false;
        base.release.exe_mode = FileMode::None;
        base.windows.product_name = "Demo".to_owned();
        base.windows.file_description = "Beschreibung".to_owned();
        base.windows.company_name = "Firma".to_owned();
        base.windows.copyright = "Copyright".to_owned();
        base.windows.icon = "assets/app.ico".to_owned();
        assert!(base.validate(directory.path()).is_empty());
        assert!(base.windows_hints(directory.path()).is_empty());

        for field in [
            "product_name",
            "file_description",
            "company_name",
            "copyright",
            "icon",
        ] {
            let mut config = base.clone();
            match field {
                "product_name" => config.windows.product_name.clear(),
                "file_description" => config.windows.file_description.clear(),
                "company_name" => config.windows.company_name.clear(),
                "copyright" => config.windows.copyright.clear(),
                "icon" => config.windows.icon.clear(),
                _ => unreachable!(),
            }
            assert!(
                config.validate(directory.path()).is_empty(),
                "{field} darf die Validierung nicht blockieren"
            );
            let hints = config.windows_hints(directory.path());
            assert_eq!(hints.len(), 1, "{field}: {hints:?}");
            assert!(hints[0].contains(&format!("windows.{field}")));
        }
    }

    #[test]
    fn complete_windows_metadata_has_no_hints() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(directory.path().join("assets")).unwrap();
        std::fs::write(
            directory.path().join("assets/app.ico"),
            [
                0u8, 0, 1, 0, 1, 0, 1, 1, 0, 0, 1, 0, 32, 0, 4, 0, 0, 0, 22, 0, 0, 0,
            ],
        )
        .unwrap();
        let mut config = ProjectConfig::default();
        config.project.name = "Demo".to_owned();
        config.windows.product_name = "Demo".to_owned();
        config.windows.file_description = "Beschreibung".to_owned();
        config.windows.company_name = "Firma".to_owned();
        config.windows.copyright = "Copyright".to_owned();
        config.windows.icon = "assets/app.ico".to_owned();
        assert!(config.windows_hints(directory.path()).is_empty());
    }

    #[test]
    fn rejects_unsafe_paths() {
        assert!(is_safe_relative_path("README.md"));
        assert!(is_safe_relative_path("docs/README.md"));
        assert!(!is_safe_relative_path("../secret.txt"));
        assert!(!is_safe_relative_path("C:\\temp\\file.txt"));
        assert!(!is_safe_relative_path("/abs/file.txt"));
        assert!(!is_safe_relative_path(""));
    }

    #[test]
    fn settings_roundtrip_and_project_registry() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("demo");
        std::fs::create_dir_all(&project).unwrap();
        let path = directory.path().join("settings.toml");
        let mut settings = AppSettings::default();
        assert!(settings.add_project(&project));
        assert!(!settings.add_project(&project));
        assert_eq!(settings.projects.len(), 1);
        settings.theme = ThemeMode::Dark;
        settings.save(&path).unwrap();
        let loaded = AppSettings::load(&path).unwrap();
        assert_eq!(loaded, settings);
        let mut loaded = loaded;
        assert!(loaded.remove_project(&project));
        assert!(!loaded.remove_project(&project));
        assert!(loaded.projects.is_empty());
    }
}
