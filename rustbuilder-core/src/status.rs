//! Automatische Projektprüfung und Statusermittlung.
//!
//! Die Prüfung ist ausschließlich lesend: Es werden weder Git-Operationen
//! ausgeführt, die das Repository verändern, noch Builds gestartet oder
//! Uploads vorgenommen.

use crate::archive::plan_release_with_bins;
use crate::config::{AppSettings, BuildTarget, ProjectConfig};
use crate::github::{GitHubError, GitHubProvider, ReleaseInfo};
use crate::project::{
    GitInfo, git_info, host_target, load_cargo_metadata, read_cargo_version, select_build_targets,
    select_package,
};
use crate::version::{parse_version, windows_version};
use semver::Version;
use std::path::{Path, PathBuf};

/// Einzelne Statusangabe eines Projekts. Mehrere Angaben können gleichzeitig
/// zutreffen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StatusFlag {
    /// Lokale Version ist veröffentlicht und das Release ist vollständig.
    UpToDate,
    /// Lokale Version ist noch nicht veröffentlicht.
    NotPublished,
    /// Ein Release existiert, aber erwartete Assets fehlen.
    IncompleteRelease,
    /// Das Git-Arbeitsverzeichnis enthält nicht eingecheckte Änderungen.
    LocalChanges,
    /// Projektkonfiguration ist unvollständig oder ungültig.
    ConfigIncomplete,
    /// Es wurde noch kein GitHub-Release veröffentlicht.
    NoReleaseYet,
    /// GitHub ist nicht erreichbar oder meldet einen API-Fehler.
    GitHubUnreachable,
    /// GitHub-Authentifizierung ist fehlgeschlagen (z. B. ungültiger Token).
    AuthFailed,
}

impl StatusFlag {
    pub fn label(self) -> &'static str {
        match self {
            StatusFlag::UpToDate => "Aktuell",
            StatusFlag::NotPublished => "Nicht veröffentlicht",
            StatusFlag::IncompleteRelease => "Release unvollständig",
            StatusFlag::LocalChanges => "Lokale Änderungen vorhanden",
            StatusFlag::ConfigIncomplete => "Konfiguration unvollständig",
            StatusFlag::NoReleaseYet => "Noch kein Release vorhanden",
            StatusFlag::GitHubUnreachable => "GitHub nicht erreichbar",
            StatusFlag::AuthFailed => "Authentifizierung fehlgeschlagen",
        }
    }

    /// Kennzeichnet eine Angabe, die Aufmerksamkeit erfordert.
    pub fn is_problem(self) -> bool {
        !matches!(self, StatusFlag::UpToDate)
    }
}

/// Gesamtergebnis der Prüfung eines Projekts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectStatus {
    pub project_dir: PathBuf,
    pub project_name: String,
    pub flags: Vec<StatusFlag>,
    pub cargo_version: Option<String>,
    pub windows_version: Option<String>,
    pub latest_github_version: Option<String>,
    pub latest_release_tag: Option<String>,
    /// Geplanter Tag der lokalen Version laut Konfiguration.
    pub release_tag: Option<String>,
    /// Existiert auf GitHub bereits ein Release mit dem geplanten Tag?
    pub release_tag_exists: bool,
    pub git: GitInfo,
    pub has_config: bool,
    /// Blockierende Konfigurationsfehler.
    pub config_issues: Vec<String>,
    /// Optionale Hinweise (nicht blockierend), z. B. fehlende Windows-Metadaten.
    pub config_hints: Vec<String>,
    pub local_artifacts: Vec<String>,
    /// Assets des passenden Releases, sonst des neuesten Releases.
    pub github_assets: Vec<String>,
    pub expected_assets: Vec<String>,
    pub missing_assets: Vec<String>,
    pub github_error: Option<String>,
    pub checked_at: String,
}

impl ProjectStatus {
    pub fn has_flag(&self, flag: StatusFlag) -> bool {
        self.flags.contains(&flag)
    }

    /// Statusangaben als Text, durch Mittelpunkt getrennt.
    pub fn summary(&self) -> String {
        if self.flags.is_empty() {
            "Keine Statusangabe".to_owned()
        } else {
            self.flags
                .iter()
                .map(|flag| flag.label())
                .collect::<Vec<_>>()
                .join(" · ")
        }
    }

    /// Ist die Version veröffentlicht und liegen keine weiteren Probleme vor?
    pub fn is_current(&self) -> bool {
        self.has_flag(StatusFlag::UpToDate) && !self.flags.iter().any(|flag| flag.is_problem())
    }
}

/// Eingabedaten für die Statusberechnung.
#[derive(Debug, Clone)]
pub struct StatusInput {
    pub project_dir: PathBuf,
    pub config: Option<ProjectConfig>,
    pub config_error: Option<String>,
    pub cargo_version: Option<String>,
    pub cargo_error: Option<String>,
    pub package_name: Option<String>,
    /// Alle zu bauenden Paket-/Binärziele in Build-Reihenfolge.
    pub targets: Vec<BuildTarget>,
    pub target_directory: Option<PathBuf>,
    pub git: GitInfo,
    pub release_root: String,
}

/// Sammelt lokale Informationen eines Projekts (ohne GitHub).
pub fn collect_status_input(project_dir: &Path, settings: &AppSettings) -> StatusInput {
    let project_dir = project_dir.to_path_buf();
    let (config, config_error) = match ProjectConfig::load_from_project(&project_dir) {
        Ok(config) => (Some(config), None),
        Err(error) => {
            let message = if ProjectConfig::exists(&project_dir) {
                format!("rustbuilder.toml ist ungültig: {error}")
            } else {
                "rustbuilder.toml fehlt im Projektverzeichnis".to_owned()
            };
            (None, Some(message))
        }
    };

    let mut cargo_version = None;
    let mut cargo_error = None;
    let mut package_name = None;
    let mut targets = Vec::new();
    let mut target_directory = None;

    match load_cargo_metadata(&project_dir) {
        Ok(metadata) => {
            target_directory = Some(PathBuf::from(&metadata.target_directory));
            let build = config
                .as_ref()
                .map(|config| config.build.clone())
                .unwrap_or_default();
            let project_hint = config
                .as_ref()
                .map(|config| config.project.name.as_str())
                .unwrap_or("");
            let package_hint = build
                .targets
                .first()
                .map(|target| target.package.trim())
                .filter(|package| !package.is_empty())
                .unwrap_or(build.package.as_str());
            match select_build_targets(&metadata, &build, project_hint) {
                Ok(selected) => targets = selected,
                Err(error) => cargo_error = Some(error.to_string()),
            }
            match select_package(&metadata, package_hint, project_hint) {
                Ok(package) => {
                    package_name = Some(package.name.clone());
                    let manifest = if package.manifest_path.is_empty() {
                        project_dir.join("Cargo.toml")
                    } else {
                        PathBuf::from(&package.manifest_path)
                    };
                    match read_cargo_version(&manifest)
                        .or_else(|_| read_cargo_version(&project_dir))
                    {
                        Ok(version) => cargo_version = Some(version),
                        Err(error) => {
                            cargo_error = Some(match cargo_error {
                                Some(existing) => format!("{existing}; {error}"),
                                None => error.to_string(),
                            });
                        }
                    }
                }
                Err(error) => {
                    cargo_error = Some(match cargo_error {
                        Some(existing) => format!("{existing}; {error}"),
                        None => error.to_string(),
                    });
                }
            }
        }
        Err(error) => cargo_error = Some(error.to_string()),
    }

    StatusInput {
        git: git_info(&project_dir),
        project_dir,
        config,
        config_error,
        cargo_version,
        cargo_error,
        package_name,
        targets,
        target_directory,
        release_root: settings.release_root.clone(),
    }
}

/// Prüft ein Projekt vollständig inklusive GitHub-Abfrage.
pub fn check_project_status(
    project_dir: &Path,
    settings: &AppSettings,
    github: Option<&dyn GitHubProvider>,
) -> ProjectStatus {
    rust_core_logging::levels::info(&format!(
        "Projektprüfung gestartet: {}",
        project_dir.display()
    ));
    let input = collect_status_input(project_dir, settings);
    let status = build_status(&input, github);
    rust_core_logging::levels::info(&format!(
        "Projektprüfung abgeschlossen: {} -> {}",
        status.project_name,
        status.summary()
    ));
    status
}

/// Berechnet den Projektstatus aus gesammelten Eingabedaten.
pub fn build_status(input: &StatusInput, github: Option<&dyn GitHubProvider>) -> ProjectStatus {
    let config = input.config.as_ref();
    let fallback_name = input
        .project_dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("Projekt")
        .to_owned();
    let project_name = config
        .map(|config| config.project.name.trim())
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| fallback_name.clone());

    let mut config_issues = Vec::new();
    if let Some(error) = &input.config_error {
        config_issues.push(error.clone());
    }
    if let Some(error) = &input.cargo_error {
        config_issues.push(format!("Cargo-Prüfung: {error}"));
    }
    if let Some(config) = config {
        for issue in config.validate(&input.project_dir) {
            if !config_issues.contains(&issue) {
                config_issues.push(issue);
            }
        }
    }

    let version = input
        .cargo_version
        .as_deref()
        .and_then(|text| parse_version(text).ok());
    let windows_version = version.as_ref().map(windows_version);
    let target = config
        .map(|config| config.build.target.trim())
        .filter(|target| !target.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(host_target);

    let mut release_tag = None;
    let mut expected_assets = Vec::new();
    let mut plan_error = None;
    if let (Some(config), Some(version)) = (config, version.as_ref())
        && !input.targets.is_empty()
    {
        let version_text = version.to_string();
        if !config.github.tag_name.trim().is_empty() {
            release_tag = Some(config.render_tag_name(&project_name, &version_text, &target));
        }
        let binaries: Vec<(String, PathBuf)> = input
            .targets
            .iter()
            .map(|build_target| {
                (
                    build_target.bin.clone(),
                    input.project_dir.join(format!("{}.exe", build_target.bin)),
                )
            })
            .collect();
        match plan_release_with_bins(
            config,
            &input.project_dir,
            &binaries,
            &version_text,
            &target,
        ) {
            Ok(plan) => expected_assets = plan.expected_asset_names(),
            Err(error) => plan_error = Some(error.to_string()),
        }
    }
    if let Some(error) = &plan_error
        && !config_issues.iter().any(|issue| issue == error)
    {
        config_issues.push(error.clone());
    }

    // Lokale Build-Artefakte.
    let mut local_artifacts = Vec::new();
    if let Some(target_directory) = &input.target_directory {
        for build_target in &input.targets {
            let exe_path = target_directory
                .join(&target)
                .join("release")
                .join(format!("{}.exe", build_target.bin));
            if let Ok(metadata) = std::fs::metadata(&exe_path)
                && metadata.is_file()
            {
                local_artifacts.push(format!(
                    "EXE: {} ({} Bytes)",
                    exe_path.display(),
                    metadata.len()
                ));
            }
        }
    }
    if !input.release_root.trim().is_empty() {
        let version_text = input.cargo_version.clone().unwrap_or_default();
        if !version_text.is_empty()
            && let Ok(directory) = crate::release::release_dir(
                Path::new(input.release_root.trim()),
                &project_name,
                &version_text,
            )
            && directory.is_dir()
        {
            let count = std::fs::read_dir(&directory)
                .map(|entries| entries.count())
                .unwrap_or(0);
            local_artifacts.push(format!(
                "Release-Verzeichnis: {} ({count} Einträge)",
                directory.display()
            ));
        }
    }

    // GitHub-Status.
    let mut flags: Vec<StatusFlag> = Vec::new();
    let mut latest_github_version = None;
    let mut latest_release_tag = None;
    let mut release_tag_exists = false;
    let mut github_assets = Vec::new();
    let mut missing_assets = Vec::new();
    let mut github_error = None;
    let mut github_complete = false;

    if let Some(config) = config.filter(|config| {
        config.github.enabled && crate::config::is_valid_repository(&config.github.repository)
    }) {
        let repository = config.github.repository.trim();
        let Some(provider) = github else {
            return finish_status(
                input,
                project_name,
                flags,
                windows_version,
                latest_github_version,
                latest_release_tag,
                release_tag,
                release_tag_exists,
                config_issues,
                local_artifacts,
                github_assets,
                expected_assets,
                missing_assets,
                github_error,
            );
        };
        match provider.latest_release(repository) {
            Err(GitHubError::AuthFailed(message)) => {
                flags.push(StatusFlag::AuthFailed);
                github_error = Some(message);
            }
            Err(
                error @ (GitHubError::Unreachable(_)
                | GitHubError::Api { .. }
                | GitHubError::NotFound(_)
                | GitHubError::Cancelled(_)
                | GitHubError::ConfirmationRequired(_)),
            ) => {
                flags.push(StatusFlag::GitHubUnreachable);
                github_error = Some(error.user_message());
            }
            Ok(latest) => {
                let mut matching: Option<ReleaseInfo> = None;
                if let Some(release) = &latest {
                    latest_release_tag = Some(release.tag_name.clone());
                    latest_github_version =
                        version_from_tag(&release.tag_name).map(|version| version.to_string());
                }
                if let Some(tag) = &release_tag {
                    if latest
                        .as_ref()
                        .is_some_and(|release| release.tag_name.eq_ignore_ascii_case(tag))
                    {
                        matching = latest.clone();
                    } else {
                        match provider.release_by_tag(repository, tag) {
                            Ok(found) => matching = found,
                            Err(GitHubError::AuthFailed(message)) => {
                                flags.push(StatusFlag::AuthFailed);
                                github_error = Some(message);
                            }
                            Err(error) => {
                                flags.push(StatusFlag::GitHubUnreachable);
                                github_error = Some(error.user_message());
                            }
                        }
                    }
                }
                if matching.is_some() {
                    release_tag_exists = true;
                }
                if let Some(release) = &matching {
                    github_assets = release
                        .assets
                        .iter()
                        .map(|asset| asset.name.clone())
                        .collect();
                    missing_assets = expected_assets
                        .iter()
                        .filter(|expected| {
                            !github_assets
                                .iter()
                                .any(|asset| asset.eq_ignore_ascii_case(expected))
                        })
                        .cloned()
                        .collect();
                } else if let Some(release) = &latest {
                    github_assets = release
                        .assets
                        .iter()
                        .map(|asset| asset.name.clone())
                        .collect();
                }
                if !flags.iter().any(|flag| {
                    matches!(flag, StatusFlag::AuthFailed | StatusFlag::GitHubUnreachable)
                }) {
                    github_complete = true;
                }
            }
        }
    }

    if github_complete {
        let local_version = version.as_ref();
        match (&latest_release_tag, release_tag_exists) {
            (None, _) => {
                flags.push(StatusFlag::NoReleaseYet);
                flags.push(StatusFlag::NotPublished);
            }
            (Some(_), true) => {
                if missing_assets.is_empty() {
                    flags.push(StatusFlag::UpToDate);
                } else {
                    flags.push(StatusFlag::IncompleteRelease);
                    if let Some(local) = local_version
                        && latest_github_version
                            .as_deref()
                            .and_then(|text| parse_version(text).ok())
                            .is_some_and(|published| published == *local)
                    {
                        flags.push(StatusFlag::UpToDate);
                    }
                }
            }
            (Some(_), false) => {
                flags.push(StatusFlag::NotPublished);
            }
        }
    }

    finish_status(
        input,
        project_name,
        flags,
        windows_version,
        latest_github_version,
        latest_release_tag,
        release_tag,
        release_tag_exists,
        config_issues,
        local_artifacts,
        github_assets,
        expected_assets,
        missing_assets,
        github_error,
    )
}

#[allow(clippy::too_many_arguments)]
fn finish_status(
    input: &StatusInput,
    project_name: String,
    mut flags: Vec<StatusFlag>,
    windows_version: Option<String>,
    latest_github_version: Option<String>,
    latest_release_tag: Option<String>,
    release_tag: Option<String>,
    release_tag_exists: bool,
    config_issues: Vec<String>,
    local_artifacts: Vec<String>,
    github_assets: Vec<String>,
    expected_assets: Vec<String>,
    missing_assets: Vec<String>,
    github_error: Option<String>,
) -> ProjectStatus {
    let has_config = input.config.is_some();
    let config_hints = input
        .config
        .as_ref()
        .map(|config| config.windows_hints(&input.project_dir))
        .unwrap_or_default();
    if !config_issues.is_empty() {
        push_flag(&mut flags, StatusFlag::ConfigIncomplete);
    }
    if input.git.available && input.git.dirty {
        push_flag(&mut flags, StatusFlag::LocalChanges);
    }
    // Gewichtung: Probleme zuerst, positive Angaben zuletzt.
    let order = [
        StatusFlag::AuthFailed,
        StatusFlag::GitHubUnreachable,
        StatusFlag::ConfigIncomplete,
        StatusFlag::LocalChanges,
        StatusFlag::IncompleteRelease,
        StatusFlag::NotPublished,
        StatusFlag::NoReleaseYet,
        StatusFlag::UpToDate,
    ];
    flags.sort_by_key(|flag| {
        order
            .iter()
            .position(|candidate| candidate == flag)
            .unwrap_or(order.len())
    });
    ProjectStatus {
        project_dir: input.project_dir.clone(),
        project_name,
        flags,
        cargo_version: input.cargo_version.clone(),
        windows_version,
        latest_github_version,
        latest_release_tag,
        release_tag,
        release_tag_exists,
        git: input.git.clone(),
        has_config,
        config_issues,
        config_hints,
        local_artifacts,
        github_assets,
        expected_assets,
        missing_assets,
        github_error,
        checked_at: rust_core_logging::timestamps::human_readable(),
    }
}

fn push_flag(flags: &mut Vec<StatusFlag>, flag: StatusFlag) {
    if !flags.contains(&flag) {
        flags.push(flag);
    }
}

/// Extrahiert eine Semver-Version aus einem Git-Tag oder Release-Namen.
///
/// Unterstützt z. B. `v1.2.0`, `1.2.0`, `DiskSize-v1.2.0` und
/// `v1.2.0-beta.1`.
pub fn version_from_tag(tag: &str) -> Option<Version> {
    let bytes = tag.as_bytes();
    for start in 0..bytes.len() {
        if !bytes[start].is_ascii_digit() {
            continue;
        }
        let suffix = &tag[start..];
        let end = suffix
            .find(|character: char| {
                !(character.is_ascii_alphanumeric() || matches!(character, '.' | '+' | '-'))
            })
            .unwrap_or(suffix.len());
        let mut candidate = &suffix[..end];
        while !candidate.is_empty() {
            if let Ok(version) = Version::parse(candidate) {
                return Some(version);
            }
            candidate = &candidate[..candidate.len() - 1];
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::FileMode;
    use crate::github::{ReleaseAsset, ReleaseRequest};
    use std::sync::Mutex;

    /// Test-Provider mit festen Antworten und Aufzeichnung der Aufrufe.
    struct FakeGitHub {
        latest: Result<Option<ReleaseInfo>, GitHubError>,
        by_tag: Result<Option<ReleaseInfo>, GitHubError>,
        calls: Mutex<Vec<String>>,
    }

    impl FakeGitHub {
        fn new(
            latest: Result<Option<ReleaseInfo>, GitHubError>,
            by_tag: Result<Option<ReleaseInfo>, GitHubError>,
        ) -> Self {
            Self {
                latest,
                by_tag,
                calls: Mutex::new(Vec::new()),
            }
        }
    }

    impl GitHubProvider for FakeGitHub {
        fn latest_release(
            &self,
            repository: &str,
        ) -> std::result::Result<Option<ReleaseInfo>, GitHubError> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("latest:{repository}"));
            self.latest.clone()
        }

        fn release_by_tag(
            &self,
            repository: &str,
            tag: &str,
        ) -> std::result::Result<Option<ReleaseInfo>, GitHubError> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("tag:{repository}:{tag}"));
            self.by_tag.clone()
        }

        fn create_release(
            &self,
            _repository: &str,
            _request: &ReleaseRequest,
        ) -> std::result::Result<ReleaseInfo, GitHubError> {
            Err(GitHubError::Api {
                status: 500,
                message: "nicht unterstützt".to_owned(),
            })
        }

        fn update_release(
            &self,
            _repository: &str,
            _release_id: u64,
            _request: &ReleaseRequest,
        ) -> std::result::Result<ReleaseInfo, GitHubError> {
            Err(GitHubError::Api {
                status: 500,
                message: "nicht unterstützt".to_owned(),
            })
        }

        fn upload_asset(
            &self,
            _repository: &str,
            _release_id: u64,
            _file_path: &Path,
            _asset_name: &str,
        ) -> std::result::Result<ReleaseAsset, GitHubError> {
            Err(GitHubError::Api {
                status: 500,
                message: "nicht unterstützt".to_owned(),
            })
        }

        fn delete_asset(
            &self,
            _repository: &str,
            _asset_id: u64,
        ) -> std::result::Result<(), GitHubError> {
            Ok(())
        }

        fn list_assets(
            &self,
            _repository: &str,
            _release_id: u64,
        ) -> std::result::Result<Vec<ReleaseAsset>, GitHubError> {
            Ok(Vec::new())
        }
    }

    fn release(tag: &str, assets: &[&str]) -> ReleaseInfo {
        ReleaseInfo {
            id: 1,
            tag_name: tag.to_owned(),
            name: Some(format!("Demo {tag}")),
            assets: assets
                .iter()
                .enumerate()
                .map(|(index, name)| ReleaseAsset {
                    id: index as u64 + 1,
                    name: (*name).to_owned(),
                    size: 10,
                    browser_download_url: None,
                })
                .collect(),
            ..Default::default()
        }
    }

    fn project_fixture() -> (tempfile::TempDir, StatusInput) {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"1.2.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        std::fs::write(root.join("README.md"), "readme").unwrap();
        std::fs::write(root.join("app.ico"), [0u8, 1, 2]).unwrap();
        let mut config = ProjectConfig::default();
        config.project.name = "Demo".to_owned();
        config.windows.product_name = "Demo".to_owned();
        config.windows.file_description = "Beschreibung".to_owned();
        config.windows.company_name = "Firma".to_owned();
        config.windows.copyright = "Copyright".to_owned();
        config.windows.icon = "app.ico".to_owned();
        config.release.zip = true;
        config.release.zip_name = "{project}-{version}.zip".to_owned();
        config.release.exe_mode = FileMode::Both;
        config.release.files.push(crate::config::ReleaseFile {
            source: "README.md".to_owned(),
            destination: "README.md".to_owned(),
            mode: FileMode::Zip,
        });
        config.github.enabled = true;
        config.github.repository = "wiederda/Demo".to_owned();
        let input = StatusInput {
            project_dir: root.to_path_buf(),
            config: Some(config),
            config_error: None,
            cargo_version: Some("1.2.0".to_owned()),
            cargo_error: None,
            package_name: Some("demo".to_owned()),
            targets: vec![BuildTarget {
                package: "demo".to_owned(),
                bin: "demo".to_owned(),
            }],
            target_directory: Some(root.join("target")),
            git: GitInfo {
                available: true,
                branch: Some("main".to_owned()),
                last_commit: Some("abc123 Test".to_owned()),
                dirty: false,
            },
            release_root: root.join("release").to_string_lossy().into_owned(),
        };
        (directory, input)
    }

    #[test]
    fn reports_up_to_date_when_release_has_all_assets() {
        let (_dir, input) = project_fixture();
        let provider = FakeGitHub::new(
            Ok(Some(release(
                "v1.2.0",
                &["demo.exe", "Demo-1.2.0.zip", "SHA256SUMS.txt"],
            ))),
            Ok(None),
        );
        let status = build_status(&input, Some(&provider));
        assert!(
            status.has_flag(StatusFlag::UpToDate),
            "{}",
            status.summary()
        );
        assert!(!status.has_flag(StatusFlag::IncompleteRelease));
        assert!(status.missing_assets.is_empty());
        assert_eq!(status.release_tag.as_deref(), Some("v1.2.0"));
        assert!(status.release_tag_exists);
        assert_eq!(status.latest_github_version.as_deref(), Some("1.2.0"));
        assert_eq!(status.windows_version.as_deref(), Some("1.2.0.0"));
        assert!(status.is_current());
    }

    #[test]
    fn reports_incomplete_release_and_missing_assets() {
        let (_dir, input) = project_fixture();
        let provider = FakeGitHub::new(Ok(Some(release("v1.2.0", &["demo.exe"]))), Ok(None));
        let status = build_status(&input, Some(&provider));
        assert!(status.has_flag(StatusFlag::IncompleteRelease));
        assert!(status.has_flag(StatusFlag::UpToDate));
        assert_eq!(
            status.missing_assets,
            vec!["Demo-1.2.0.zip".to_owned(), "SHA256SUMS.txt".to_owned()]
        );
        assert!(!status.is_current());
    }

    #[test]
    fn reports_no_release_yet_and_not_published() {
        let (_dir, input) = project_fixture();
        let provider = FakeGitHub::new(Ok(None), Ok(None));
        let status = build_status(&input, Some(&provider));
        assert!(status.has_flag(StatusFlag::NoReleaseYet));
        assert!(status.has_flag(StatusFlag::NotPublished));
        assert!(!status.has_flag(StatusFlag::UpToDate));
    }

    #[test]
    fn reports_not_published_when_newer_local_version_exists() {
        let (_dir, input) = project_fixture();
        let provider = FakeGitHub::new(Ok(Some(release("v1.1.0", &["demo.exe"]))), Ok(None));
        let status = build_status(&input, Some(&provider));
        assert!(status.has_flag(StatusFlag::NotPublished));
        assert!(!status.has_flag(StatusFlag::NoReleaseYet));
        assert_eq!(status.latest_github_version.as_deref(), Some("1.1.0"));
    }

    #[test]
    fn combines_local_changes_with_current_version() {
        let (_dir, mut input) = project_fixture();
        input.git.dirty = true;
        let provider = FakeGitHub::new(
            Ok(Some(release(
                "v1.2.0",
                &["demo.exe", "Demo-1.2.0.zip", "SHA256SUMS.txt"],
            ))),
            Ok(None),
        );
        let status = build_status(&input, Some(&provider));
        assert!(status.has_flag(StatusFlag::UpToDate));
        assert!(status.has_flag(StatusFlag::LocalChanges));
        assert!(!status.is_current());
    }

    #[test]
    fn reports_github_unreachable_and_auth_failure() {
        let (_dir, input) = project_fixture();
        let unreachable = FakeGitHub::new(
            Err(GitHubError::Unreachable("Zeitüberschreitung".to_owned())),
            Ok(None),
        );
        let status = build_status(&input, Some(&unreachable));
        assert!(status.has_flag(StatusFlag::GitHubUnreachable));
        assert!(!status.has_flag(StatusFlag::UpToDate));
        assert!(status.github_error.unwrap().contains("nicht erreichbar"));

        let auth = FakeGitHub::new(
            Err(GitHubError::AuthFailed("Bad credentials".to_owned())),
            Ok(None),
        );
        let status = build_status(&input, Some(&auth));
        assert!(status.has_flag(StatusFlag::AuthFailed));
        assert!(!status.has_flag(StatusFlag::GitHubUnreachable));
        let _ = unreachable.calls.lock().unwrap().len();
    }

    #[test]
    fn reports_incomplete_configuration_without_github_call() {
        let (_dir, mut input) = project_fixture();
        input.config.as_mut().unwrap().windows.icon = "fehlt.ico".to_owned();
        input.config.as_mut().unwrap().github.repository = "ungueltig".to_owned();
        input.config.as_mut().unwrap().release.files[0].source = "fehlt.md".to_owned();
        let provider = FakeGitHub::new(Ok(None), Ok(None));
        let status = build_status(&input, Some(&provider));
        assert!(status.has_flag(StatusFlag::ConfigIncomplete));
        assert!(
            status
                .config_issues
                .iter()
                .any(|issue| issue.contains("Quelldatei nicht gefunden"))
        );
        assert!(
            status
                .config_issues
                .iter()
                .any(|issue| issue.contains("owner/repo"))
        );
        // Fehlende optionale Windows-Angaben sind Hinweise, keine Fehler.
        assert!(
            !status
                .config_issues
                .iter()
                .any(|issue| issue.contains("windows."))
        );
        assert!(
            status
                .config_hints
                .iter()
                .any(|hint| hint.contains("windows.icon"))
        );
        assert!(provider.calls.lock().unwrap().is_empty());
        assert!(!status.has_flag(StatusFlag::AuthFailed));
    }

    #[test]
    fn missing_optional_windows_metadata_is_hint_not_config_issue() {
        let (_dir, mut input) = project_fixture();
        let config = input.config.as_mut().unwrap();
        config.windows = crate::config::WindowsSection::default();
        let provider = FakeGitHub::new(
            Ok(Some(release(
                "v1.2.0",
                &["demo.exe", "Demo-1.2.0.zip", "SHA256SUMS.txt"],
            ))),
            Ok(None),
        );
        let status = build_status(&input, Some(&provider));
        assert!(!status.config_issues.iter().any(|i| i.contains("windows.")));
        assert!(!status.has_flag(StatusFlag::ConfigIncomplete));
        assert!(status.has_flag(StatusFlag::UpToDate));
        assert_eq!(status.config_hints.len(), 5);
    }

    #[test]
    fn lists_local_artifacts_when_present() {
        let (directory, input) = project_fixture();
        let exe_dir = directory
            .path()
            .join("target")
            .join("x86_64-pc-windows-msvc")
            .join("release");
        std::fs::create_dir_all(&exe_dir).unwrap();
        std::fs::write(exe_dir.join("demo.exe"), b"exe").unwrap();
        let release_path = directory.path().join("release").join("Demo").join("1.2.0");
        std::fs::create_dir_all(&release_path).unwrap();
        std::fs::write(release_path.join("demo.exe"), b"exe").unwrap();
        let provider = FakeGitHub::new(
            Ok(Some(release(
                "v1.2.0",
                &["demo.exe", "Demo-1.2.0.zip", "SHA256SUMS.txt"],
            ))),
            Ok(None),
        );
        let status = build_status(&input, Some(&provider));
        assert!(
            status
                .local_artifacts
                .iter()
                .any(|item| item.starts_with("EXE:"))
        );
        assert!(
            status
                .local_artifacts
                .iter()
                .any(|item| item.starts_with("Release-Verzeichnis:"))
        );
    }

    #[test]
    fn extracts_versions_from_tags() {
        assert_eq!(version_from_tag("v1.2.0").unwrap(), Version::new(1, 2, 0));
        assert_eq!(
            version_from_tag("Demo-v1.3.0-beta.1").unwrap(),
            Version::parse("1.3.0-beta.1").unwrap()
        );
        assert_eq!(
            version_from_tag("release-0.1.0").unwrap(),
            Version::new(0, 1, 0)
        );
        assert!(version_from_tag("nightly").is_none());
    }

    #[test]
    fn collects_status_input_for_temp_project() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(
            directory.path().join("Cargo.toml"),
            "[package]\nname = \"mini\"\nversion = \"0.4.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(directory.path().join("src")).unwrap();
        std::fs::write(directory.path().join("src/main.rs"), "fn main() {}").unwrap();
        let mut config = ProjectConfig::default();
        config.project.name = "Mini".to_owned();
        config.save_to_project(directory.path()).unwrap();
        let settings = AppSettings {
            release_root: directory
                .path()
                .join("release")
                .to_string_lossy()
                .into_owned(),
            ..Default::default()
        };
        let input = collect_status_input(directory.path(), &settings);
        assert_eq!(input.cargo_version.as_deref(), Some("0.4.0"));
        assert_eq!(
            input.targets,
            vec![BuildTarget {
                package: "mini".to_owned(),
                bin: "mini".to_owned(),
            }]
        );
        assert!(input.config.is_some());
    }

    #[test]
    fn missing_config_marks_config_incomplete() {
        let directory = tempfile::tempdir().unwrap();
        let settings = AppSettings::default();
        let input = collect_status_input(directory.path(), &settings);
        let status = build_status(&input, None);
        assert!(status.has_flag(StatusFlag::ConfigIncomplete));
        assert!(
            status
                .config_issues
                .iter()
                .any(|issue| issue.contains("rustbuilder.toml"))
        );
        assert!(!status.has_config);
    }
}
