//! GitHub-Release-Verwaltung über die GitHub-REST-API.
//!
//! Die HTTP-Kommunikation erfolgt über `rust-core-network`. Tokens werden nur
//! im Authorization-Header verwendet und niemals protokolliert.

use rust_core_error::{CoreError, Result as CoreResult};
use rust_core_network::blocking::{self, HttpResponse};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

const API_VERSION: &str = "2022-11-28";
const MAX_RESPONSE_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitHubError {
    /// Netzwerkfehler, Timeout oder nicht erreichbarer Server.
    Unreachable(String),
    /// Token fehlt oder wurde abgelehnt.
    AuthFailed(String),
    /// Ressource existiert nicht (z. B. Release oder Asset).
    NotFound(String),
    /// Sonstiger API-Fehler mit HTTP-Status.
    Api { status: u16, message: String },
    /// Vorgang wurde durch den Benutzer abgebrochen.
    Cancelled(String),
    /// Eine ausdrückliche Bestätigung (z. B. zum Ersetzen von Assets) fehlt.
    ConfirmationRequired(String),
}

impl GitHubError {
    pub fn user_message(&self) -> String {
        match self {
            GitHubError::Unreachable(message) => {
                format!("GitHub ist nicht erreichbar: {message}")
            }
            GitHubError::AuthFailed(message) => {
                format!("GitHub-Authentifizierung fehlgeschlagen: {message}")
            }
            GitHubError::NotFound(message) => format!("GitHub-Ressource nicht gefunden: {message}"),
            GitHubError::Api { status, message } => {
                format!("GitHub-API-Fehler ({status}): {message}")
            }
            GitHubError::Cancelled(message) => format!("Vorgang abgebrochen: {message}"),
            GitHubError::ConfirmationRequired(message) => {
                format!("Bestätigung erforderlich: {message}")
            }
        }
    }
}

impl std::fmt::Display for GitHubError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.user_message())
    }
}

impl std::error::Error for GitHubError {}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ReleaseAsset {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub browser_download_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ReleaseInfo {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub target_commitish: Option<String>,
    #[serde(default)]
    pub html_url: Option<String>,
    #[serde(default)]
    pub upload_url: Option<String>,
    #[serde(default)]
    pub assets: Vec<ReleaseAsset>,
}

impl ReleaseInfo {
    pub fn display_name(&self) -> &str {
        self.name
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(&self.tag_name)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ReleaseRequest {
    pub tag_name: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    pub draft: bool,
    pub prerelease: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub make_latest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_commitish: Option<String>,
}

impl ReleaseRequest {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        tag_name: &str,
        name: &str,
        body: &str,
        draft: bool,
        prerelease: bool,
        make_latest: bool,
        target_commitish: &str,
    ) -> Self {
        Self {
            tag_name: tag_name.trim().to_owned(),
            name: name.trim().to_owned(),
            body: Some(body.to_owned()).filter(|text| !text.trim().is_empty()),
            draft,
            prerelease,
            make_latest: Some(if make_latest { "true" } else { "false" }.to_owned()),
            target_commitish: Some(target_commitish.trim().to_owned())
                .filter(|value| !value.is_empty()),
        }
    }
}

/// Abstrakte GitHub-Schnittstelle für Statusprüfung und Tests.
pub trait GitHubProvider: Send + Sync {
    fn latest_release(
        &self,
        repository: &str,
    ) -> std::result::Result<Option<ReleaseInfo>, GitHubError>;

    fn release_by_tag(
        &self,
        repository: &str,
        tag: &str,
    ) -> std::result::Result<Option<ReleaseInfo>, GitHubError>;

    fn create_release(
        &self,
        repository: &str,
        request: &ReleaseRequest,
    ) -> std::result::Result<ReleaseInfo, GitHubError>;

    fn update_release(
        &self,
        repository: &str,
        release_id: u64,
        request: &ReleaseRequest,
    ) -> std::result::Result<ReleaseInfo, GitHubError>;

    fn upload_asset(
        &self,
        repository: &str,
        release_id: u64,
        file_path: &Path,
        asset_name: &str,
    ) -> std::result::Result<ReleaseAsset, GitHubError>;

    fn delete_asset(&self, repository: &str, asset_id: u64)
    -> std::result::Result<(), GitHubError>;

    fn list_assets(
        &self,
        repository: &str,
        release_id: u64,
    ) -> std::result::Result<Vec<ReleaseAsset>, GitHubError>;
}

/// GitHub-Client auf Basis der rust-core-network-Blockierungsfunktionen.
#[derive(Debug, Clone)]
pub struct GitHubClient {
    token: String,
    timeout: Duration,
    api_base: String,
    upload_base: String,
}

impl GitHubClient {
    pub fn new(token: impl Into<String>) -> Self {
        Self::with_base_urls(
            token,
            "https://api.github.com",
            "https://uploads.github.com",
        )
    }

    pub fn with_base_urls(
        token: impl Into<String>,
        api_base: impl Into<String>,
        upload_base: impl Into<String>,
    ) -> Self {
        Self {
            token: token.into(),
            timeout: Duration::from_secs(60),
            api_base: api_base.into(),
            upload_base: upload_base.into(),
        }
    }

    fn has_token(&self) -> bool {
        !self.token.trim().is_empty()
    }

    fn headers(&self, content_type: Option<&str>) -> Vec<(&'static str, String)> {
        let mut headers = Vec::new();
        if !self.token.trim().is_empty() {
            headers.push(("Authorization", format!("Bearer {}", self.token.trim())));
        }
        headers.push(("Accept", "application/vnd.github+json".to_owned()));
        headers.push(("X-GitHub-Api-Version", API_VERSION.to_owned()));
        headers.push(("User-Agent", "RustBuilder".to_owned()));
        if let Some(content_type) = content_type {
            headers.push(("Content-Type", content_type.to_owned()));
        }
        headers
    }

    fn as_header_refs<'a>(headers: &'a [(&'static str, String)]) -> Vec<(&'static str, &'a str)> {
        headers
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect()
    }

    fn api_url(&self, path: &str) -> String {
        format!("{}{}", self.api_base.trim_end_matches('/'), path)
    }

    fn upload_url(&self, path: &str) -> String {
        format!("{}{}", self.upload_base.trim_end_matches('/'), path)
    }

    fn request_json<T: DeserializeOwned>(
        &self,
        method: &str,
        url: &str,
        body: Option<Vec<u8>>,
        allow_not_found: bool,
    ) -> std::result::Result<Option<T>, GitHubError> {
        // Lesezugriffe auf öffentliche Repositorys sind auch ohne Token möglich;
        // schreibende Aufrufe benötigen immer einen Token.
        if !self.has_token() && method != "GET" {
            return Err(GitHubError::AuthFailed(
                "Kein GitHub-Token gespeichert".to_owned(),
            ));
        }
        let headers = if body.is_some() {
            self.headers(Some("application/json"))
        } else {
            self.headers(None)
        };
        let header_refs = Self::as_header_refs(&headers);
        let response = blocking::request_bytes(
            method,
            url,
            &header_refs,
            body.as_deref(),
            self.timeout,
            MAX_RESPONSE_BYTES,
        )
        .map_err(|error| GitHubError::Unreachable(error.to_string()))?;
        if response.status == 404 && allow_not_found {
            return Ok(None);
        }
        if !response.is_success() {
            return Err(classify_response(&response));
        }
        if response.body.is_empty() {
            return Ok(None);
        }
        serde_json::from_slice(&response.body)
            .map(Some)
            .map_err(|error| GitHubError::Api {
                status: response.status,
                message: format!("Antwort konnte nicht ausgewertet werden: {error}"),
            })
    }
}

fn classify_response(response: &HttpResponse) -> GitHubError {
    let text = response.text();
    let message = extract_api_message(&text);
    match response.status {
        401 => GitHubError::AuthFailed(message),
        403 => {
            let lower = text.to_lowercase();
            if lower.contains("bad credentials")
                || lower.contains("requires authentication")
                || lower.contains("resource not accessible")
            {
                GitHubError::AuthFailed(message)
            } else {
                GitHubError::Api {
                    status: response.status,
                    message,
                }
            }
        }
        404 => GitHubError::NotFound(message),
        status => GitHubError::Api { status, message },
    }
}

fn extract_api_message(body: &str) -> String {
    #[derive(Deserialize)]
    struct ApiError {
        message: Option<String>,
        documentation_url: Option<String>,
    }
    if let Ok(parsed) = serde_json::from_str::<ApiError>(body)
        && let Some(message) = parsed.message
    {
        return match parsed.documentation_url {
            Some(url) if !url.is_empty() => format!("{message} ({url})"),
            _ => message,
        };
    }
    let trimmed = body.trim();
    if trimmed.is_empty() {
        "Unbekannter GitHub-Fehler".to_owned()
    } else {
        trimmed.chars().take(500).collect()
    }
}

/// Prozentkodiert einen Pfadsegment- oder Query-Wert.
pub fn percent_encode(value: &str) -> String {
    let mut result = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        let is_unreserved =
            byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'.' | b'_' | b'~');
        if is_unreserved {
            result.push(*byte as char);
        } else {
            result.push_str(&format!("%{byte:02X}"));
        }
    }
    result
}

impl GitHubProvider for GitHubClient {
    fn latest_release(
        &self,
        repository: &str,
    ) -> std::result::Result<Option<ReleaseInfo>, GitHubError> {
        let url = self.api_url(&format!("/repos/{repository}/releases/latest"));
        self.request_json("GET", &url, None, true)
    }

    fn release_by_tag(
        &self,
        repository: &str,
        tag: &str,
    ) -> std::result::Result<Option<ReleaseInfo>, GitHubError> {
        let url = self.api_url(&format!(
            "/repos/{repository}/releases/tags/{}",
            percent_encode(tag)
        ));
        self.request_json("GET", &url, None, true)
    }

    fn create_release(
        &self,
        repository: &str,
        request: &ReleaseRequest,
    ) -> std::result::Result<ReleaseInfo, GitHubError> {
        let url = self.api_url(&format!("/repos/{repository}/releases"));
        let body = serde_json::to_vec(request).map_err(|error| GitHubError::Api {
            status: 0,
            message: format!("Release-Anfrage konnte nicht serialisiert werden: {error}"),
        })?;
        self.request_json::<ReleaseInfo>("POST", &url, Some(body), false)?
            .ok_or_else(|| GitHubError::Api {
                status: 500,
                message: "Leere Antwort beim Erstellen des Releases".to_owned(),
            })
    }

    fn update_release(
        &self,
        repository: &str,
        release_id: u64,
        request: &ReleaseRequest,
    ) -> std::result::Result<ReleaseInfo, GitHubError> {
        let url = self.api_url(&format!("/repos/{repository}/releases/{release_id}"));
        let body = serde_json::to_vec(request).map_err(|error| GitHubError::Api {
            status: 0,
            message: format!("Release-Anfrage konnte nicht serialisiert werden: {error}"),
        })?;
        self.request_json::<ReleaseInfo>("PATCH", &url, Some(body), false)?
            .ok_or_else(|| GitHubError::Api {
                status: 500,
                message: "Leere Antwort beim Aktualisieren des Releases".to_owned(),
            })
    }

    fn upload_asset(
        &self,
        repository: &str,
        release_id: u64,
        file_path: &Path,
        asset_name: &str,
    ) -> std::result::Result<ReleaseAsset, GitHubError> {
        if !self.has_token() {
            return Err(GitHubError::AuthFailed(
                "Kein GitHub-Token gespeichert".to_owned(),
            ));
        }
        let url = self.upload_url(&format!(
            "/repos/{repository}/releases/{release_id}/assets?name={}",
            percent_encode(asset_name)
        ));
        let headers = self.headers(Some("application/octet-stream"));
        let header_refs = Self::as_header_refs(&headers);
        let response = blocking::upload_file(
            "POST",
            &url,
            &header_refs,
            file_path,
            self.timeout,
            MAX_RESPONSE_BYTES,
        )
        .map_err(|error| GitHubError::Unreachable(error.to_string()))?;
        if !response.is_success() {
            return Err(classify_response(&response));
        }
        serde_json::from_slice(&response.body).map_err(|error| GitHubError::Api {
            status: response.status,
            message: format!("Upload-Antwort konnte nicht ausgewertet werden: {error}"),
        })
    }

    fn delete_asset(
        &self,
        repository: &str,
        asset_id: u64,
    ) -> std::result::Result<(), GitHubError> {
        let url = self.api_url(&format!("/repos/{repository}/releases/assets/{asset_id}"));
        let _: Option<serde_json::Value> = self.request_json("DELETE", &url, None, true)?;
        Ok(())
    }

    fn list_assets(
        &self,
        repository: &str,
        release_id: u64,
    ) -> std::result::Result<Vec<ReleaseAsset>, GitHubError> {
        let url = self.api_url(&format!("/repos/{repository}/releases/{release_id}/assets"));
        Ok(self
            .request_json::<Vec<ReleaseAsset>>("GET", &url, None, false)?
            .unwrap_or_default())
    }
}

/// Aktion, wenn auf GitHub bereits ein Release mit dem vorgesehenen Tag existiert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExistingReleaseAction {
    /// Release-Felder aktualisieren, Assets unverändert lassen.
    UpdateRelease,
    /// Release-Felder aktualisieren und nur fehlende Assets hinzufügen.
    AddAssets,
    /// Release-Felder aktualisieren, gleichnamige Assets löschen und neu hochladen.
    ReplaceAssets,
    /// Vorgang abbrechen.
    Cancel,
}

impl ExistingReleaseAction {
    pub const ALL: [ExistingReleaseAction; 4] = [
        ExistingReleaseAction::UpdateRelease,
        ExistingReleaseAction::AddAssets,
        ExistingReleaseAction::ReplaceAssets,
        ExistingReleaseAction::Cancel,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ExistingReleaseAction::UpdateRelease => "Bestehenden Release aktualisieren",
            ExistingReleaseAction::AddAssets => "Neue Assets hinzufügen",
            ExistingReleaseAction::ReplaceAssets => "Vorhandene Assets ersetzen",
            ExistingReleaseAction::Cancel => "Vorgang abbrechen",
        }
    }
}

/// Eine hochzuladende Datei für ein GitHub-Release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadAsset {
    /// Name des Assets im Release.
    pub name: String,
    /// Lokale Datei.
    pub path: PathBuf,
    pub size: u64,
}

impl UploadAsset {
    pub fn new(name: impl Into<String>, path: impl Into<PathBuf>, size: u64) -> Self {
        Self {
            name: name.into(),
            path: path.into(),
            size,
        }
    }
}

/// Ergebnis einer Veröffentlichung.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PublishReport {
    pub release: Option<ReleaseInfo>,
    pub created: bool,
    pub updated: bool,
    pub uploaded: Vec<String>,
    pub skipped: Vec<String>,
    pub deleted: Vec<String>,
}

/// Baut eine Release-Anfrage aus Konfiguration und GUI-Werten.
pub fn release_request_from_config(
    config: &crate::config::ProjectConfig,
    version: &str,
    target: &str,
    body: &str,
) -> ReleaseRequest {
    let project = config.project.name.trim();
    ReleaseRequest::new(
        &config.render_tag_name(project, version, target),
        &config.render_release_name(project, version, target),
        body,
        config.github.draft,
        config.github.prerelease,
        config.github.make_latest,
        &config.github.target_commitish,
    )
}

fn emit_publish(observer: &mut dyn crate::release::ReleaseObserver, percent: u8, stage: &str) {
    observer.on_progress(percent, stage);
}

fn log_publish(observer: &mut dyn crate::release::ReleaseObserver, message: &str) {
    observer.on_log("INFO", message);
    rust_core_logging::levels::info(message);
}

fn log_publish_error(observer: &mut dyn crate::release::ReleaseObserver, message: &str) {
    observer.on_log("ERROR", message);
    rust_core_logging::levels::error(message);
}

/// Veröffentlicht ein Release auf GitHub.
///
/// Bestehende Releases mit gleichem Tag werden nur gemäß `action` verändert.
/// Das Löschen oder Ersetzen von Assets erfordert `action = ReplaceAssets`
/// **und** `replace_confirmed = true`. Ohne Token schlagen schreibende
/// Aufrufe mit [`GitHubError::AuthFailed`] fehl. Tokens werden nie
/// protokolliert.
#[allow(clippy::too_many_arguments)]
pub fn publish_release(
    provider: &dyn GitHubProvider,
    repository: &str,
    request: &ReleaseRequest,
    assets: &[UploadAsset],
    existing: Option<&ReleaseInfo>,
    action: ExistingReleaseAction,
    replace_confirmed: bool,
    cancel: &std::sync::atomic::AtomicBool,
    observer: &mut dyn crate::release::ReleaseObserver,
) -> std::result::Result<PublishReport, GitHubError> {
    let result = publish_release_inner(
        provider,
        repository,
        request,
        assets,
        existing,
        action,
        replace_confirmed,
        cancel,
        observer,
    );
    if let Err(error) = &result {
        log_publish_error(
            observer,
            &format!(
                "GitHub-Veröffentlichung fehlgeschlagen (Repository {repository}, Tag {}): {error}",
                request.tag_name
            ),
        );
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn publish_release_inner(
    provider: &dyn GitHubProvider,
    repository: &str,
    request: &ReleaseRequest,
    assets: &[UploadAsset],
    existing: Option<&ReleaseInfo>,
    action: ExistingReleaseAction,
    replace_confirmed: bool,
    cancel: &std::sync::atomic::AtomicBool,
    observer: &mut dyn crate::release::ReleaseObserver,
) -> std::result::Result<PublishReport, GitHubError> {
    use std::sync::atomic::Ordering;
    let mut report = PublishReport::default();
    log_publish(
        observer,
        &format!(
            "GitHub-Veröffentlichung gestartet: Repository {repository}, Tag '{}', Name '{}', \
             {} Asset(s)",
            request.tag_name,
            request.name,
            assets.len()
        ),
    );

    let release = match existing {
        None => {
            emit_publish(observer, 10, "GitHub-Release erstellen");
            log_publish(
                observer,
                &format!(
                    "GitHub-API: POST /repos/{repository}/releases (Tag '{}')",
                    request.tag_name
                ),
            );
            let release = provider.create_release(repository, request)?;
            report.created = true;
            release
        }
        Some(existing) => {
            match action {
                ExistingReleaseAction::Cancel => {
                    return Err(GitHubError::Cancelled(
                        "Veröffentlichung wurde abgebrochen; bestehendes Release bleibt unverändert"
                            .to_owned(),
                    ));
                }
                ExistingReleaseAction::ReplaceAssets if !replace_confirmed => {
                    return Err(GitHubError::ConfirmationRequired(
                        "Das Ersetzen vorhandener Assets muss ausdrücklich bestätigt werden"
                            .to_owned(),
                    ));
                }
                _ => {}
            }
            emit_publish(observer, 10, "Bestehendes GitHub-Release aktualisieren");
            log_publish(
                observer,
                &format!(
                    "GitHub-API: PATCH /repos/{repository}/releases/{} (Tag '{}', Aktion: {})",
                    existing.id,
                    request.tag_name,
                    action.label()
                ),
            );
            let updated = provider.update_release(repository, existing.id, request)?;
            report.updated = true;
            updated
        }
    };

    let existing_assets: Vec<ReleaseAsset> = existing
        .map(|release| release.assets.clone())
        .unwrap_or_default();

    let upload_plan: Vec<&UploadAsset> = match (existing, action) {
        (Some(_), ExistingReleaseAction::UpdateRelease) => {
            for asset in assets {
                report.skipped.push(asset.name.clone());
            }
            Vec::new()
        }
        (Some(_), ExistingReleaseAction::AddAssets) => {
            let mut planned = Vec::new();
            for asset in assets {
                let already_exists = existing_assets
                    .iter()
                    .any(|existing| existing.name.eq_ignore_ascii_case(&asset.name));
                if already_exists {
                    report.skipped.push(asset.name.clone());
                } else {
                    planned.push(asset);
                }
            }
            planned
        }
        _ => assets.iter().collect(),
    };

    if existing.is_some() && action == ExistingReleaseAction::ReplaceAssets {
        for asset in &upload_plan {
            if cancel.load(Ordering::Relaxed) {
                return Err(GitHubError::Cancelled(
                    "Veröffentlichung vor dem Ersetzen von Assets abgebrochen".to_owned(),
                ));
            }
            if let Some(old) = existing_assets
                .iter()
                .find(|old| old.name.eq_ignore_ascii_case(&asset.name))
            {
                emit_publish(
                    observer,
                    15,
                    &format!("Vorhandenes Asset ersetzen: {}", asset.name),
                );
                log_publish(
                    observer,
                    &format!(
                        "GitHub-API: DELETE /repos/{repository}/releases/assets/{} (Asset '{}')",
                        old.id, old.name
                    ),
                );
                provider.delete_asset(repository, old.id)?;
                report.deleted.push(asset.name.clone());
            }
        }
    }

    let total = upload_plan.len().max(1);
    for (index, asset) in upload_plan.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(GitHubError::Cancelled(
                "Veröffentlichung vor dem nächsten Upload abgebrochen".to_owned(),
            ));
        }
        let percent = 20 + (((index) * 75) / total) as u8;
        emit_publish(
            observer,
            percent,
            &format!("Asset hochladen: {}", asset.name),
        );
        log_publish(
            observer,
            &format!(
                "GitHub-API: POST Upload-Asset '{}' ({} Bytes) an Release {}",
                asset.name, asset.size, release.id
            ),
        );
        provider.upload_asset(repository, release.id, &asset.path, &asset.name)?;
        report.uploaded.push(asset.name.clone());
    }

    emit_publish(observer, 100, "GitHub-Veröffentlichung abgeschlossen");
    log_publish(
        observer,
        &format!(
            "GitHub-Veröffentlichung abgeschlossen: {} hochgeladen, {} übersprungen, {} ersetzt",
            report.uploaded.len(),
            report.skipped.len(),
            report.deleted.len()
        ),
    );
    report.release = Some(release);
    Ok(report)
}

/// Baut die Upload-Liste aus einem Release-Ergebnis.
pub fn upload_assets_from_result(result: &crate::release::ReleaseResult) -> Vec<UploadAsset> {
    result
        .upload_files()
        .into_iter()
        .filter_map(|file| {
            file.upload_name
                .clone()
                .map(|name| UploadAsset::new(name, file.absolute_path.clone(), file.size))
        })
        .collect()
}

/// Lädt Release Notes aus einer Datei oder einem CHANGELOG-Abschnitt.
pub fn load_release_notes(
    project_dir: &Path,
    changelog_file: &str,
    version: &str,
) -> CoreResult<String> {
    let path = project_dir.join(changelog_file);
    let content = std::fs::read_to_string(&path).map_err(|error| {
        CoreError::Filesystem(format!(
            "Release-Notes-Datei '{}' kann nicht gelesen werden: {error}",
            path.display()
        ))
    })?;
    let parsed = crate::version::parse_version(version)?;
    crate::version::changelog_section(&content, &parsed).ok_or_else(|| {
        CoreError::Validation(format!(
            "Kein Abschnitt für Version {version} in '{}' gefunden",
            path.display()
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_encoding_escapes_special_characters() {
        assert_eq!(percent_encode("v1.2.0"), "v1.2.0");
        assert_eq!(percent_encode("Disk Size.zip"), "Disk%20Size.zip");
        assert_eq!(percent_encode("a/b"), "a%2Fb");
    }

    #[test]
    fn serializes_release_request() {
        let request = ReleaseRequest::new(
            "v1.2.0",
            "DiskSize v1.2.0",
            "Notizen",
            false,
            false,
            true,
            "",
        );
        let value = serde_json::to_value(&request).unwrap();
        assert_eq!(value["tag_name"], "v1.2.0");
        assert_eq!(value["name"], "DiskSize v1.2.0");
        assert_eq!(value["body"], "Notizen");
        assert_eq!(value["make_latest"], "true");
        assert!(value.get("target_commitish").is_none());
        let roundtrip: ReleaseRequest = serde_json::from_value(value).unwrap();
        assert_eq!(roundtrip, request);
    }

    #[test]
    fn parses_release_info_with_assets() {
        let release: ReleaseInfo = serde_json::from_str(
            r#"{
                "id": 42,
                "tag_name": "v1.2.0",
                "name": "DiskSize v1.2.0",
                "draft": false,
                "prerelease": false,
                "html_url": "https://github.com/wiederda/DiskSize/releases/tag/v1.2.0",
                "assets": [
                    {"id": 7, "name": "DiskSize.exe", "size": 1234, "browser_download_url": "https://example.invalid/a"}
                ]
            }"#,
        )
        .unwrap();
        assert_eq!(release.id, 42);
        assert_eq!(release.display_name(), "DiskSize v1.2.0");
        assert_eq!(release.assets.len(), 1);
        assert_eq!(release.assets[0].name, "DiskSize.exe");
    }

    #[derive(Default)]
    struct RecordingProvider {
        calls: std::sync::Mutex<Vec<String>>,
        create_error: Option<GitHubError>,
    }

    impl RecordingProvider {
        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }

        fn record(&self, call: impl Into<String>) {
            self.calls.lock().unwrap().push(call.into());
        }
    }

    impl GitHubProvider for RecordingProvider {
        fn latest_release(
            &self,
            _repository: &str,
        ) -> std::result::Result<Option<ReleaseInfo>, GitHubError> {
            Ok(None)
        }

        fn release_by_tag(
            &self,
            _repository: &str,
            _tag: &str,
        ) -> std::result::Result<Option<ReleaseInfo>, GitHubError> {
            Ok(None)
        }

        fn create_release(
            &self,
            repository: &str,
            request: &ReleaseRequest,
        ) -> std::result::Result<ReleaseInfo, GitHubError> {
            self.record(format!("create:{repository}:{}", request.tag_name));
            if let Some(error) = &self.create_error {
                return Err(error.clone());
            }
            Ok(ReleaseInfo {
                id: 100,
                tag_name: request.tag_name.clone(),
                name: Some(request.name.clone()),
                ..Default::default()
            })
        }

        fn update_release(
            &self,
            repository: &str,
            release_id: u64,
            request: &ReleaseRequest,
        ) -> std::result::Result<ReleaseInfo, GitHubError> {
            self.record(format!("update:{repository}:{release_id}:{}", request.name));
            Ok(ReleaseInfo {
                id: release_id,
                tag_name: request.tag_name.clone(),
                name: Some(request.name.clone()),
                ..Default::default()
            })
        }

        fn upload_asset(
            &self,
            _repository: &str,
            release_id: u64,
            _file_path: &Path,
            asset_name: &str,
        ) -> std::result::Result<ReleaseAsset, GitHubError> {
            self.record(format!("upload:{release_id}:{asset_name}"));
            Ok(ReleaseAsset {
                id: 1,
                name: asset_name.to_owned(),
                size: 1,
                browser_download_url: None,
            })
        }

        fn delete_asset(
            &self,
            _repository: &str,
            asset_id: u64,
        ) -> std::result::Result<(), GitHubError> {
            self.record(format!("delete:{asset_id}"));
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

    fn sample_request() -> ReleaseRequest {
        ReleaseRequest::new(
            "v1.2.0",
            "Demo v1.2.0",
            "Notizen",
            false,
            false,
            true,
            "main",
        )
    }

    fn sample_assets() -> Vec<UploadAsset> {
        vec![
            UploadAsset::new("demo.exe", PathBuf::from("demo.exe"), 100),
            UploadAsset::new("Demo-1.2.0.zip", PathBuf::from("Demo-1.2.0.zip"), 80),
        ]
    }

    fn existing_release() -> ReleaseInfo {
        ReleaseInfo {
            id: 55,
            tag_name: "v1.2.0".to_owned(),
            name: Some("Demo v1.2.0".to_owned()),
            assets: vec![ReleaseAsset {
                id: 7,
                name: "demo.exe".to_owned(),
                size: 90,
                browser_download_url: None,
            }],
            ..Default::default()
        }
    }

    #[test]
    fn creates_new_release_and_uploads_all_assets() {
        let provider = RecordingProvider::default();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let mut observer = crate::release::NoopObserver;
        let report = publish_release(
            &provider,
            "wiederda/Demo",
            &sample_request(),
            &sample_assets(),
            None,
            ExistingReleaseAction::UpdateRelease,
            false,
            &cancel,
            &mut observer,
        )
        .unwrap();
        assert!(report.created);
        assert!(!report.updated);
        assert_eq!(report.uploaded, vec!["demo.exe", "Demo-1.2.0.zip"]);
        assert_eq!(
            provider.calls(),
            vec![
                "create:wiederda/Demo:v1.2.0",
                "upload:100:demo.exe",
                "upload:100:Demo-1.2.0.zip"
            ]
        );
    }

    #[test]
    fn propagates_unreachable_github_error() {
        let provider = RecordingProvider {
            create_error: Some(GitHubError::Unreachable("keine Verbindung".to_owned())),
            ..Default::default()
        };
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let mut observer = crate::release::NoopObserver;
        let error = publish_release(
            &provider,
            "wiederda/Demo",
            &sample_request(),
            &sample_assets(),
            None,
            ExistingReleaseAction::AddAssets,
            false,
            &cancel,
            &mut observer,
        )
        .unwrap_err();
        assert!(matches!(error, GitHubError::Unreachable(_)));
        assert!(error.user_message().contains("nicht erreichbar"));
        assert_eq!(provider.calls().len(), 1);
    }

    #[test]
    fn existing_release_can_be_updated_without_touching_assets() {
        let provider = RecordingProvider::default();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let mut observer = crate::release::NoopObserver;
        let existing = existing_release();
        let report = publish_release(
            &provider,
            "wiederda/Demo",
            &sample_request(),
            &sample_assets(),
            Some(&existing),
            ExistingReleaseAction::UpdateRelease,
            false,
            &cancel,
            &mut observer,
        )
        .unwrap();
        assert!(!report.created);
        assert!(report.updated);
        assert!(report.uploaded.is_empty());
        assert_eq!(report.skipped, vec!["demo.exe", "Demo-1.2.0.zip"]);
        assert_eq!(
            provider.calls(),
            vec!["update:wiederda/Demo:55:Demo v1.2.0"]
        );
    }

    #[test]
    fn existing_release_can_add_missing_assets() {
        let provider = RecordingProvider::default();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let mut observer = crate::release::NoopObserver;
        let existing = existing_release();
        let report = publish_release(
            &provider,
            "wiederda/Demo",
            &sample_request(),
            &sample_assets(),
            Some(&existing),
            ExistingReleaseAction::AddAssets,
            false,
            &cancel,
            &mut observer,
        )
        .unwrap();
        assert_eq!(report.skipped, vec!["demo.exe"]);
        assert_eq!(report.uploaded, vec!["Demo-1.2.0.zip"]);
        assert_eq!(
            provider.calls(),
            vec![
                "update:wiederda/Demo:55:Demo v1.2.0",
                "upload:55:Demo-1.2.0.zip"
            ]
        );
    }

    #[test]
    fn replacing_assets_requires_explicit_confirmation() {
        let provider = RecordingProvider::default();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let mut observer = crate::release::NoopObserver;
        let existing = existing_release();
        let error = publish_release(
            &provider,
            "wiederda/Demo",
            &sample_request(),
            &sample_assets(),
            Some(&existing),
            ExistingReleaseAction::ReplaceAssets,
            false,
            &cancel,
            &mut observer,
        )
        .unwrap_err();
        assert!(matches!(error, GitHubError::ConfirmationRequired(_)));
        assert!(provider.calls().is_empty());
        assert!(existing.assets.iter().any(|asset| asset.name == "demo.exe"));
    }

    #[test]
    fn confirmed_replace_deletes_and_reuploads_assets() {
        let provider = RecordingProvider::default();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let mut observer = crate::release::NoopObserver;
        let existing = existing_release();
        let report = publish_release(
            &provider,
            "wiederda/Demo",
            &sample_request(),
            &sample_assets(),
            Some(&existing),
            ExistingReleaseAction::ReplaceAssets,
            true,
            &cancel,
            &mut observer,
        )
        .unwrap();
        assert_eq!(report.deleted, vec!["demo.exe"]);
        assert_eq!(report.uploaded, vec!["demo.exe", "Demo-1.2.0.zip"]);
        assert_eq!(
            provider.calls(),
            vec![
                "update:wiederda/Demo:55:Demo v1.2.0",
                "delete:7",
                "upload:55:demo.exe",
                "upload:55:Demo-1.2.0.zip"
            ]
        );
    }

    #[test]
    fn existing_release_can_be_cancelled() {
        let provider = RecordingProvider::default();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let mut observer = crate::release::NoopObserver;
        let existing = existing_release();
        let error = publish_release(
            &provider,
            "wiederda/Demo",
            &sample_request(),
            &sample_assets(),
            Some(&existing),
            ExistingReleaseAction::Cancel,
            false,
            &cancel,
            &mut observer,
        )
        .unwrap_err();
        assert!(matches!(error, GitHubError::Cancelled(_)));
        assert!(provider.calls().is_empty());
    }

    #[test]
    fn release_request_uses_configuration_defaults() {
        let mut config = crate::config::ProjectConfig::default();
        config.project.name = "Demo".to_owned();
        config.github.tag_name = "v{version}".to_owned();
        config.github.name = "{project} v{version}".to_owned();
        config.github.draft = true;
        config.github.prerelease = true;
        config.github.make_latest = false;
        config.github.target_commitish = "main".to_owned();
        let request =
            release_request_from_config(&config, "1.2.0", "x86_64-pc-windows-msvc", "Text");
        assert_eq!(request.tag_name, "v1.2.0");
        assert_eq!(request.name, "Demo v1.2.0");
        assert_eq!(request.body.as_deref(), Some("Text"));
        assert!(request.draft);
        assert!(request.prerelease);
        assert_eq!(request.make_latest.as_deref(), Some("false"));
        assert_eq!(request.target_commitish.as_deref(), Some("main"));
    }
}
