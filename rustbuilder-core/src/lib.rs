//! Fachlogik von RustBuilder.
//!
//! Die Bibliothek enthält die vollständige Projekt-, Build-, Archiv- und
//! GitHub-Logik. Die GUI verwendet ausschließlich diese APIs und enthält
//! keine eigene Build-, Paketierungs- oder Veröffentlichungslogik.

pub mod archive;
pub mod build;
pub mod config;
pub mod github;
pub mod metadata;
pub mod project;
pub mod release;
pub mod status;
pub mod version;

pub use archive::{
    CHECKSUM_FILE, ChecksumEntry, FileOrigin, PlannedFile, ReleasePlan, create_release_zip,
    plan_release, plan_release_with_bins, sha256_bytes, sha256_file, write_checksums,
};
pub use build::{
    BuildLine, CargoBuildRequest, cargo_build_args, compile_resource_file,
    encoded_rustflags_with_resource, find_rc_exe, generate_rc, generate_rc_with_icon,
    prepare_windows_resources, prepare_windows_resources_named, run_cargo_build,
};
pub use config::{
    APP_NAME, AppSettings, BuildSection, BuildTarget, FileMode, GithubSection, ProjectConfig,
    ProjectSection, ReleaseFile, ReleaseSection, ThemeMode, WindowsSection, config_dir,
    delete_github_token, ensure_project_config_ignored, is_valid_repository, load_github_token,
    load_or_default_settings, log_dir, log_file, normalize_project_path, same_path, settings_path,
    store_github_token,
};
pub use github::{
    ExistingReleaseAction, GitHubClient, GitHubError, GitHubProvider, PublishReport, ReleaseAsset,
    ReleaseInfo, ReleaseRequest, UploadAsset, publish_release, release_request_from_config,
    upload_assets_from_result,
};
pub use metadata::{
    IconInfo, WindowsFileInfo, inspect_icon, resolve_icon, windows_file_info, windows_hints,
};
pub use project::{
    CargoMetadata, CargoPackage, CargoTarget, GitInfo, ProjectVersion, VersionSource,
    cargo_program, git_info, host_target, load_cargo_metadata, read_cargo_version,
    read_project_version, resolve_project_version, resolve_version_for_manifest, rustc_program,
    select_bin, select_bins, select_build_targets, select_package,
};
pub use release::{
    DirectoryState, NoopObserver, PreviewAction, PreviewFile, ReleaseObserver, ReleaseOptions,
    ReleaseResult, ReleasedFile, collect_and_write_checksums, copy_planned_files,
    prepare_release_directory, preview_upload_files, release_dir, run_release,
};
pub use status::{
    ProjectStatus, StatusFlag, StatusInput, build_status, check_project_status,
    collect_status_input, version_from_tag,
};
pub use version::{
    VersionBump, VersionChange, VersionChangeRequest, architecture_for_target, bump_version,
    change_project_version, changelog_section, compare_versions, parse_version, render_template,
    windows_version,
};
