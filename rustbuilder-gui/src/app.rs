//! Anwendungszustand und Hintergrundaufgaben der RustBuilder-GUI.

use crate::ui;
use crate::ui::projects::ProjectEditor;
use crate::ui::publish::PublishState;
use crate::ui::theme;
use eframe::egui;
use rustbuilder_core::{
    AppSettings, GitHubClient, GitHubProvider, ProjectStatus, PublishReport, ReleaseInfo,
    ReleaseObserver, ReleaseOptions, ReleaseResult, ThemeMode, check_project_status, config,
    load_github_token, log_dir, log_file, normalize_project_path, publish_release, run_release,
    same_path,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Dashboard,
    Projects,
    Build,
    Publish,
    Log,
    Settings,
}

impl Page {
    pub const ALL: [Page; 6] = [
        Page::Dashboard,
        Page::Projects,
        Page::Build,
        Page::Publish,
        Page::Log,
        Page::Settings,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Page::Dashboard => "Übersicht",
            Page::Projects => "Projekte",
            Page::Build => "Build",
            Page::Publish => "Veröffentlichung",
            Page::Log => "Protokoll",
            Page::Settings => "Einstellungen",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Page::Dashboard => "▦",
            Page::Projects => "▣",
            Page::Build => "⚙",
            Page::Publish => "⇪",
            Page::Log => "≡",
            Page::Settings => "⚙",
        }
    }
}

/// Eine Zeile im In-Memory-Protokoll der GUI.
#[derive(Debug, Clone)]
pub struct LogEntry {
    pub time: String,
    pub level: String,
    pub message: String,
}

/// Thread-sicherer Protokollpuffer für die Anzeige.
#[derive(Debug, Default)]
pub struct LogBuffer {
    entries: Mutex<Vec<LogEntry>>,
}

impl LogBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fügt einen Eintrag hinzu (ohne Datei-Logging).
    pub fn record(&self, level: &str, message: &str) {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        entries.push(LogEntry {
            time: rust_core_logging::timestamps::human_readable(),
            level: level.to_owned(),
            message: message.to_owned(),
        });
        let max_entries = 4000;
        if entries.len() > max_entries {
            let overflow = entries.len() - max_entries;
            entries.drain(0..overflow);
        }
    }

    pub fn snapshot(&self) -> Vec<LogEntry> {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn clear(&self) {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

/// Gemeinsamer Fortschritt und Ausgabezeilen einer Hintergrundaufgabe.
#[derive(Debug, Clone)]
pub struct SharedProgress {
    pub percent: u8,
    pub stage: String,
    pub lines: Vec<String>,
}

impl Default for SharedProgress {
    fn default() -> Self {
        Self {
            percent: 0,
            stage: "Bereit".to_owned(),
            lines: Vec::new(),
        }
    }
}

impl SharedProgress {
    pub fn push_line(&mut self, line: String) {
        self.lines.push(line);
        let max_lines = 400;
        if self.lines.len() > max_lines {
            let overflow = self.lines.len() - max_lines;
            self.lines.drain(0..overflow);
        }
    }
}

/// Beobachter, der Fortschritt und Protokoll in gemeinsame Puffer schreibt.
pub struct JobObserver {
    progress: Arc<Mutex<SharedProgress>>,
    log: Arc<LogBuffer>,
}

impl JobObserver {
    pub fn new(progress: Arc<Mutex<SharedProgress>>, log: Arc<LogBuffer>) -> Self {
        Self { progress, log }
    }
}

impl ReleaseObserver for JobObserver {
    fn on_progress(&mut self, percent: u8, stage: &str) {
        let mut progress = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        progress.percent = percent;
        progress.stage = stage.to_owned();
    }

    fn on_log(&mut self, level: &str, message: &str) {
        self.log.record(level, message);
        let mut progress = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        progress.push_line(format!("[{level}] {message}"));
    }
}

pub struct StatusJob {
    pub receiver: Receiver<ProjectStatus>,
    pub total: usize,
    pub completed: usize,
}

pub struct BuildJob {
    pub project_path: String,
    pub progress: Arc<Mutex<SharedProgress>>,
    pub cancel: Arc<AtomicBool>,
    pub receiver: Receiver<std::result::Result<ReleaseResult, String>>,
}

pub struct PublishJob {
    pub project_path: String,
    pub progress: Arc<Mutex<SharedProgress>>,
    pub cancel: Arc<AtomicBool>,
    pub receiver: Receiver<std::result::Result<PublishReport, String>>,
}

pub struct ExistingCheckJob {
    pub project_path: String,
    pub repository: String,
    pub tag: String,
    pub receiver: Receiver<std::result::Result<Option<ReleaseInfo>, String>>,
}

pub struct RustBuilderApp {
    pub settings: AppSettings,
    pub page: Page,
    pub log: Arc<LogBuffer>,
    pub startup_notice: Option<String>,
    pub settings_message: Option<(bool, String)>,
    pub statuses: HashMap<String, ProjectStatus>,
    pub status_job: Option<StatusJob>,
    pub selected_project: Option<String>,
    pub new_project_path: String,
    pub project_message: Option<(bool, String)>,
    pub editor: Option<ProjectEditor>,
    pub editor_error: Option<String>,
    pub build_job: Option<BuildJob>,
    pub build_overwrite: bool,
    pub build_message: Option<(bool, String)>,
    pub last_release: Option<(String, ReleaseResult)>,
    pub publish: PublishState,
    pub publish_job: Option<PublishJob>,
    pub existing_job: Option<ExistingCheckJob>,
    pub token_input: String,
    pub token_present: bool,
    pub applied_theme: Option<ThemeMode>,
}

impl RustBuilderApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::install_style(&cc.egui_ctx);

        let mut startup_notice = None;
        let log_directory = log_dir();
        if let Err(error) = std::fs::create_dir_all(&log_directory) {
            startup_notice = Some(format!(
                "Log-Verzeichnis '{}' konnte nicht erstellt werden: {error}",
                log_directory.display()
            ));
        }
        let log_file_path = log_file();
        if let Err(error) =
            rust_core_logging::file::init_file_logger(&log_file_path.to_string_lossy())
        {
            let message = format!("Datei-Logging konnte nicht initialisiert werden: {error}");
            startup_notice = Some(match startup_notice {
                Some(existing) => format!("{existing} · {message}"),
                None => message,
            });
        }

        let (settings, settings_error) = config::load_or_default_settings();
        let log = Arc::new(LogBuffer::new());
        rust_core_logging::levels::info("RustBuilder gestartet");
        log.record("INFO", "RustBuilder gestartet");
        if let Some(error) = &settings_error {
            log.record(
                "WARN",
                &format!("Einstellungen konnten nicht geladen werden: {error}"),
            );
        }
        let token_present = load_github_token(&settings.github_token_env).is_some();
        let selected_project = settings.projects.first().cloned();
        let mut app = Self {
            settings,
            page: Page::Dashboard,
            log,
            startup_notice,
            settings_message: settings_error.map(|error| (false, error)),
            statuses: HashMap::new(),
            status_job: None,
            selected_project,
            new_project_path: String::new(),
            project_message: None,
            editor: None,
            editor_error: None,
            build_job: None,
            build_overwrite: false,
            build_message: None,
            last_release: None,
            publish: PublishState::default(),
            publish_job: None,
            existing_job: None,
            token_input: String::new(),
            token_present,
            applied_theme: None,
        };
        theme::apply(&cc.egui_ctx, app.settings.theme);
        app.applied_theme = Some(app.settings.theme);
        if app.settings.check_on_startup && !app.settings.projects.is_empty() {
            app.start_status_check();
        }
        app
    }

    pub fn log_info(&self, message: &str) {
        rust_core_logging::levels::info(message);
        self.log.record("INFO", message);
    }

    pub fn log_warn(&self, message: &str) {
        rust_core_logging::levels::warn(message);
        self.log.record("WARN", message);
    }

    pub fn log_error(&self, message: &str) {
        rust_core_logging::levels::error(message);
        self.log.record("ERROR", message);
    }

    pub fn refresh_token_status(&mut self) {
        self.token_present = load_github_token(&self.settings.github_token_env).is_some();
    }

    pub fn status_for(&self, project_path: &str) -> Option<&ProjectStatus> {
        let key = normalize_project_path(std::path::Path::new(project_path));
        self.statuses.get(&key)
    }

    pub fn select_project(&mut self, project_path: &str) {
        if self.selected_project.as_deref() != Some(project_path) {
            self.selected_project = Some(project_path.to_owned());
            self.editor = None;
            self.editor_error = None;
            self.publish.reset_for_project();
            self.build_overwrite = false;
            self.build_message = None;
        }
    }

    pub fn navigate(&mut self, page: Page) {
        self.page = page;
    }

    /// Öffnet oder lädt den Projekt-Editor für das ausgewählte Projekt.
    pub fn ensure_editor(&mut self) {
        let Some(path) = self.selected_project.clone() else {
            self.editor = None;
            return;
        };
        if self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.project_path == path)
        {
            return;
        }
        match ProjectEditor::open(&path) {
            Ok(editor) => {
                self.editor = Some(editor);
                self.editor_error = None;
            }
            Err(error) => {
                self.editor = None;
                self.editor_error = Some(error);
            }
        }
    }

    pub fn save_settings(&mut self) -> bool {
        match self.settings.save(&config::settings_path()) {
            Ok(()) => {
                self.settings_message = Some((true, "Einstellungen gespeichert.".to_owned()));
                self.log_info("Einstellungen gespeichert");
                self.refresh_token_status();
                true
            }
            Err(error) => {
                let message = format!("Einstellungen konnten nicht gespeichert werden: {error}");
                self.settings_message = Some((false, message.clone()));
                self.log_error(&message);
                false
            }
        }
    }

    /// Startet die asynchrone Prüfung aller registrierten Projekte.
    pub fn start_status_check(&mut self) {
        if self.status_job.is_some() {
            return;
        }
        let projects = self.settings.projects.clone();
        if projects.is_empty() {
            self.statuses.clear();
            return;
        }
        let settings = self.settings.clone();
        let log = self.log.clone();
        let (sender, receiver) = mpsc::channel();
        let total = projects.len();
        self.statuses.clear();
        self.log_info(&format!("Projektprüfung gestartet ({total} Projekte)"));
        thread::spawn(move || {
            let token = load_github_token(&settings.github_token_env).unwrap_or_default();
            let provider = GitHubClient::new(token);
            for project in projects {
                let directory = PathBuf::from(&project);
                let status = check_project_status(&directory, &settings, Some(&provider));
                if let Some(error) = &status.github_error {
                    log.record(
                        "WARN",
                        &format!("GitHub ({}): {error}", status.project_name),
                    );
                }
                log.record(
                    "INFO",
                    &format!(
                        "Projektprüfung {}: {}",
                        status.project_name,
                        status.summary()
                    ),
                );
                if sender.send(status).is_err() {
                    break;
                }
            }
        });
        self.status_job = Some(StatusJob {
            receiver,
            total,
            completed: 0,
        });
    }

    /// Speichert ungespeicherte Änderungen des Projekt-Editors, bevor eine
    /// Aktion (Release-Build, Veröffentlichung) die Konfiguration von der
    /// Platte liest.
    fn save_dirty_editor_for(&mut self, project_path: &str) -> Result<(), String> {
        {
            let Some(editor) = self.editor.as_mut() else {
                return Ok(());
            };
            if !same_path(&editor.project_path, project_path) || !editor.is_dirty() {
                return Ok(());
            }
            editor.save().map_err(|error| {
                format!(
                    "Ungespeicherte Projektkonfiguration konnte nicht gespeichert werden: {error}"
                )
            })?;
        }
        self.log_info(&format!(
            "Projektkonfiguration automatisch gespeichert: {project_path}"
        ));
        Ok(())
    }

    pub fn start_build(&mut self) {
        if self.build_job.is_some() {
            return;
        }
        let Some(project_path) = self.selected_project.clone() else {
            self.build_message = Some((false, "Bitte zuerst ein Projekt auswählen.".to_owned()));
            return;
        };
        if let Err(message) = self.save_dirty_editor_for(&project_path) {
            self.build_message = Some((false, message));
            return;
        }
        let settings = self.settings.clone();
        let options = ReleaseOptions {
            overwrite_existing_dir: self.build_overwrite,
        };
        let progress = Arc::new(Mutex::new(SharedProgress {
            percent: 0,
            stage: "Build wird vorbereitet".to_owned(),
            lines: Vec::new(),
        }));
        let cancel = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = mpsc::channel();
        let log = self.log.clone();
        let progress_thread = progress.clone();
        let cancel_thread = cancel.clone();
        let path_thread = project_path.clone();
        self.build_message = None;
        self.last_release = None;
        self.log_info(&format!(
            "Release-Build angefordert für {} (bestehendes Verzeichnis überschreiben: {})",
            project_path, self.build_overwrite
        ));
        thread::spawn(move || {
            let project_dir = PathBuf::from(&path_thread);
            let mut observer = JobObserver::new(progress_thread, log);
            let result = run_release(
                &project_dir,
                &settings,
                options,
                &cancel_thread,
                &mut observer,
            )
            .map_err(|error| error.to_string());
            let _ = sender.send(result);
        });
        self.build_job = Some(BuildJob {
            project_path,
            progress,
            cancel,
            receiver,
        });
    }

    pub fn cancel_build(&mut self) {
        if let Some(job) = &self.build_job {
            job.cancel.store(true, Ordering::Relaxed);
            self.log_warn("Abbruch des Release-Builds angefordert");
        }
    }

    /// Startet die Prüfung, ob auf GitHub bereits ein Release mit dem Tag existiert.
    pub fn start_existing_check(&mut self) {
        if self.existing_job.is_some() {
            return;
        }
        let Some(project_path) = self.selected_project.clone() else {
            return;
        };
        let Some((config, _version, target)) = self.publish.loaded_context() else {
            self.publish.existing_state = crate::ui::publish::ExistingState::Error(
                "Projektkonfiguration oder Cargo-Version konnte nicht geladen werden.".to_owned(),
            );
            return;
        };
        let repository = self.publish.form.repository.trim().to_owned();
        let tag = self.publish.form.tag_name.trim().to_owned();
        if !rustbuilder_core::config::is_valid_repository(&repository) {
            self.publish.existing_state = crate::ui::publish::ExistingState::Error(
                "github.repository muss die Form 'owner/repo' haben.".to_owned(),
            );
            return;
        }
        if tag.is_empty() {
            self.publish.existing_state = crate::ui::publish::ExistingState::Error(
                "github.tag_name darf nicht leer sein.".to_owned(),
            );
            return;
        }
        let _ = (config, target);
        let token = load_github_token(&self.settings.github_token_env).unwrap_or_default();
        let (sender, receiver) = mpsc::channel();
        let repo_thread = repository.clone();
        let tag_thread = tag.clone();
        let log = self.log.clone();
        self.publish.existing_state = crate::ui::publish::ExistingState::Checking;
        self.publish.last_checked_repository = repository.clone();
        self.publish.last_checked_tag = tag.clone();
        self.log_info(&format!(
            "GitHub-Release-Status wird geprüft: {repository} Tag {tag}"
        ));
        thread::spawn(move || {
            let provider = GitHubClient::new(token);
            let result = provider
                .release_by_tag(&repo_thread, &tag_thread)
                .map_err(|error| error.user_message());
            match &result {
                Ok(Some(release)) => log.record(
                    "INFO",
                    &format!(
                        "GitHub-Release gefunden: {repo_thread} Tag {tag_thread} ({} Assets)",
                        release.assets.len()
                    ),
                ),
                Ok(None) => log.record(
                    "INFO",
                    &format!("Kein GitHub-Release mit Tag {tag_thread} in {repo_thread} vorhanden"),
                ),
                Err(error) => {
                    log.record("WARN", &format!("GitHub-Prüfung fehlgeschlagen: {error}"))
                }
            }
            let _ = sender.send(result);
        });
        self.existing_job = Some(ExistingCheckJob {
            project_path,
            repository,
            tag,
            receiver,
        });
    }

    pub fn start_publish(&mut self) {
        if self.publish_job.is_some() {
            return;
        }
        let Some(project_path) = self.selected_project.clone() else {
            return;
        };
        if let Err(message) = self.save_dirty_editor_for(&project_path) {
            self.publish.message = Some((false, message));
            return;
        }
        self.publish.ensure_context(&project_path);
        if self.publish.context.is_none() {
            let message = self
                .publish
                .context_error
                .clone()
                .unwrap_or_else(|| "Projektdaten konnten nicht geladen werden.".to_owned());
            self.publish.message = Some((false, message));
            return;
        }
        let last_release = self
            .last_release
            .as_ref()
            .filter(|(path, _)| *path == project_path)
            .map(|(_, result)| result.clone());
        let release_root = self.settings.release_root.clone();
        let assets = match self
            .publish
            .upload_assets(&release_root, last_release.as_ref())
        {
            Ok(assets) => assets,
            Err(message) => {
                self.publish.message = Some((false, message));
                return;
            }
        };
        let form = self.publish.form.clone();
        let repository = form.repository.trim().to_owned();
        if !rustbuilder_core::config::is_valid_repository(&repository) {
            self.publish.message = Some((
                false,
                "Repository muss die Form 'owner/repo' haben.".to_owned(),
            ));
            return;
        }
        if form.tag_name.trim().is_empty() || form.name.trim().is_empty() {
            self.publish.message = Some((
                false,
                "Tag und Release-Name dürfen nicht leer sein.".to_owned(),
            ));
            return;
        }
        let existing = match &self.publish.existing_state {
            crate::ui::publish::ExistingState::Found(release)
                if self.publish.check_matches_current_form() =>
            {
                Some(release.clone())
            }
            crate::ui::publish::ExistingState::NoneFound
                if self.publish.check_matches_current_form() =>
            {
                None
            }
            _ => {
                self.publish.message = Some((
                    false,
                    "Bitte den GitHub-Release-Status für Repository und Tag prüfen, bevor veröffentlicht wird."
                        .to_owned(),
                ));
                return;
            }
        };
        let action = self.publish.action;
        if existing.is_some() && action == rustbuilder_core::ExistingReleaseAction::Cancel {
            self.publish.message = Some((
                false,
                "Vorgang abgebrochen: Es wurde keine Aktion für das bestehende Release gewählt."
                    .to_owned(),
            ));
            return;
        }
        if existing.is_some()
            && action == rustbuilder_core::ExistingReleaseAction::ReplaceAssets
            && !self.publish.replace_confirmed
        {
            self.publish.message = Some((
                false,
                "Das Ersetzen vorhandener Assets muss ausdrücklich bestätigt werden.".to_owned(),
            ));
            return;
        }
        let Some(token) = load_github_token(&self.settings.github_token_env) else {
            self.publish.message = Some((
                false,
                "Kein GitHub-Token gespeichert. Bitte unter Einstellungen hinterlegen.".to_owned(),
            ));
            self.refresh_token_status();
            return;
        };
        let request = rustbuilder_core::ReleaseRequest::new(
            &form.tag_name,
            &form.name,
            &form.body,
            form.draft,
            form.prerelease,
            form.make_latest,
            &form.target_commitish,
        );
        let replace_confirmed = self.publish.replace_confirmed;
        let progress = Arc::new(Mutex::new(SharedProgress {
            percent: 0,
            stage: "Veröffentlichung wird vorbereitet".to_owned(),
            lines: Vec::new(),
        }));
        let cancel = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = mpsc::channel();
        let log = self.log.clone();
        let progress_thread = progress.clone();
        let cancel_thread = cancel.clone();
        self.publish.message = None;
        self.log_info(&format!(
            "GitHub-Veröffentlichung angefordert: {repository} Tag '{}' mit {} Asset(s) aus Release-Verzeichnis {}",
            request.tag_name,
            assets.len(),
            release_root
        ));
        thread::spawn(move || {
            let provider = GitHubClient::new(token);
            let mut observer = JobObserver::new(progress_thread, log);
            let result = publish_release(
                &provider,
                &repository,
                &request,
                &assets,
                existing.as_ref(),
                action,
                replace_confirmed,
                &cancel_thread,
                &mut observer,
            )
            .map_err(|error| error.user_message());
            let _ = sender.send(result);
        });
        self.publish_job = Some(PublishJob {
            project_path,
            progress,
            cancel,
            receiver,
        });
    }

    pub fn cancel_publish(&mut self) {
        if let Some(job) = &self.publish_job {
            job.cancel.store(true, Ordering::Relaxed);
            self.log_warn("Abbruch der GitHub-Veröffentlichung angefordert");
        }
    }

    pub fn any_job_running(&self) -> bool {
        self.status_job.is_some()
            || self.build_job.is_some()
            || self.publish_job.is_some()
            || self.existing_job.is_some()
    }

    fn poll_background(&mut self) {
        // Projektprüfungen.
        let mut updates = Vec::new();
        let mut finished = false;
        if let Some(job) = &mut self.status_job {
            loop {
                match job.receiver.try_recv() {
                    Ok(status) => updates.push(status),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        finished = true;
                        break;
                    }
                }
            }
            job.completed += updates.len();
            if job.completed >= job.total {
                finished = true;
            }
        }
        let count = updates.len();
        for status in updates {
            let key = normalize_project_path(&status.project_dir);
            self.statuses.insert(key, status);
        }
        if finished && self.status_job.is_some() {
            let total = self.status_job.as_ref().map(|job| job.total).unwrap_or(0);
            self.status_job = None;
            self.log_info(&format!(
                "Projektprüfung abgeschlossen ({count} neue Ergebnisse, {total} Projekte)"
            ));
        }

        // Release-Build.
        let mut build_result = None;
        if let Some(job) = &self.build_job {
            match job.receiver.try_recv() {
                Ok(result) => build_result = Some(result),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    build_result =
                        Some(Err("Hintergrundaufgabe wurde unerwartet beendet".to_owned()));
                }
            }
        }
        if let Some(result) = build_result {
            let job = self.build_job.take();
            match result {
                Ok(release) => {
                    self.log_info(&format!(
                        "Release-Build erfolgreich: {} v{} in {}",
                        release.project,
                        release.version,
                        release.release_dir.display()
                    ));
                    self.build_message = Some((
                        true,
                        format!(
                            "Release-Build erfolgreich: {} v{}",
                            release.project, release.version
                        ),
                    ));
                    if let Some(job) = job {
                        self.last_release = Some((job.project_path, release));
                    }
                    self.start_status_check();
                }
                Err(message) => {
                    self.log_error(&format!("Release-Build fehlgeschlagen: {message}"));
                    self.build_message =
                        Some((false, format!("Release-Build fehlgeschlagen: {message}")));
                }
            }
        }

        // GitHub-Veröffentlichung.
        let mut publish_result = None;
        if let Some(job) = &self.publish_job {
            match job.receiver.try_recv() {
                Ok(result) => publish_result = Some(result),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    publish_result =
                        Some(Err("Hintergrundaufgabe wurde unerwartet beendet".to_owned()));
                }
            }
        }
        if let Some(result) = publish_result {
            let job = self.publish_job.take();
            let same_project = job.as_ref().is_some_and(|job| {
                self.selected_project.as_deref() == Some(job.project_path.as_str())
            });
            match result {
                Ok(report) => {
                    let message = format!(
                        "Veröffentlichung abgeschlossen: {} hochgeladen, {} übersprungen, {} ersetzt.",
                        report.uploaded.len(),
                        report.skipped.len(),
                        report.deleted.len()
                    );
                    self.log_info(&message);
                    if same_project {
                        self.publish.message = Some((true, message));
                        self.publish.existing_state = crate::ui::publish::ExistingState::NotChecked;
                        self.publish.last_release_report = Some(report);
                    }
                    self.start_status_check();
                }
                Err(message) => {
                    self.log_error(&format!(
                        "GitHub-Veröffentlichung fehlgeschlagen: {message}"
                    ));
                    if same_project {
                        self.publish.message =
                            Some((false, format!("Veröffentlichung fehlgeschlagen: {message}")));
                    }
                }
            }
        }

        // Prüfung bestehender GitHub-Releases.
        let mut check_result = None;
        if let Some(job) = &self.existing_job {
            match job.receiver.try_recv() {
                Ok(result) => {
                    check_result = Some((
                        job.project_path.clone(),
                        job.repository.clone(),
                        job.tag.clone(),
                        result,
                    ));
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    check_result = Some((
                        job.project_path.clone(),
                        job.repository.clone(),
                        job.tag.clone(),
                        Err("Prüfung wurde unerwartet beendet".to_owned()),
                    ));
                }
            }
        }
        if let Some((project_path, repository, tag, result)) = check_result {
            self.existing_job = None;
            if self.publish.project_path == project_path
                && self.publish.form.repository.trim() == repository
                && self.publish.form.tag_name.trim() == tag
            {
                self.publish.existing_state = match result {
                    Ok(Some(release)) => crate::ui::publish::ExistingState::Found(release),
                    Ok(None) => crate::ui::publish::ExistingState::NoneFound,
                    Err(message) => crate::ui::publish::ExistingState::Error(message),
                };
            }
        }
    }
}

impl eframe::App for RustBuilderApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_background();
        if self.applied_theme != Some(self.settings.theme) {
            theme::apply(ui.ctx(), self.settings.theme);
            self.applied_theme = Some(self.settings.theme);
        }
        ui::app_ui(self, ui);
        if self.any_job_running() {
            ui.ctx().request_repaint_after(Duration::from_millis(120));
        }
    }
}
