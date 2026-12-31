//! Seite „Veröffentlichung“: GitHub-Release-Felder, Vorschau, Prüfung
//! bestehender Releases und Upload mit ausdrücklicher Bestätigung.

use crate::app::{Page, RustBuilderApp};
use crate::ui::theme;
use crate::ui::{
    BannerKind, accent_button, badge, banner, card, code_block, danger_button, format_size,
    labeled_input, labeled_multiline, page_header, secondary_button, section_title, sub_card,
};
use eframe::egui::{self, RichText, TextEdit, Ui};
use rust_core_gui::file_select::pick_file_with_title;
use rustbuilder_core::github::load_release_notes;
use rustbuilder_core::{
    CHECKSUM_FILE, ExistingReleaseAction, PublishReport, ReleaseInfo, ReleaseResult, UploadAsset,
    plan_release_with_bins, release_dir, select_build_targets, select_package, windows_version,
};
use std::path::{Path, PathBuf};

/// Ergebnis der Prüfung, ob auf GitHub bereits ein Release mit dem Tag besteht.
#[derive(Debug, Clone, PartialEq)]
pub enum ExistingState {
    NotChecked,
    Checking,
    NoneFound,
    Found(ReleaseInfo),
    Error(String),
}

/// In der GUI bearbeitbare GitHub-Release-Felder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishForm {
    pub repository: String,
    pub tag_name: String,
    pub name: String,
    pub body: String,
    pub draft: bool,
    pub prerelease: bool,
    pub make_latest: bool,
    pub target_commitish: String,
}

impl Default for PublishForm {
    fn default() -> Self {
        Self {
            repository: String::new(),
            tag_name: String::new(),
            name: String::new(),
            body: String::new(),
            draft: false,
            prerelease: false,
            make_latest: true,
            target_commitish: String::new(),
        }
    }
}

/// Geladene Projektdaten für die Veröffentlichung.
#[derive(Debug, Clone)]
pub struct PublishContext {
    pub project_dir: PathBuf,
    pub config: rustbuilder_core::ProjectConfig,
    pub version: String,
    pub windows_version: String,
    pub target: String,
    /// Ausgewählte Binaries mit ihren erwarteten Release-Pfaden.
    pub binaries: Vec<(String, PathBuf)>,
}

/// Eine Datei in der Upload-Vorschau.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewUpload {
    pub name: String,
    pub path: PathBuf,
    pub size: Option<u64>,
    pub kind: &'static str,
    pub exists: bool,
}

/// Vorschau der Veröffentlichung.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleasePreview {
    pub project: String,
    pub version: String,
    pub release_dir: PathBuf,
    pub assets: Vec<PreviewUpload>,
    pub missing: Vec<String>,
    /// `true`, wenn die Vorschau aus dem in dieser Sitzung erstellten Build stammt.
    pub from_build: bool,
}

/// Zustand der Veröffentlichungsseite.
#[derive(Debug, Clone)]
pub struct PublishState {
    pub project_path: String,
    pub context_loaded: bool,
    pub context: Option<PublishContext>,
    pub context_error: Option<String>,
    pub form: PublishForm,
    pub existing_state: ExistingState,
    pub last_checked_repository: String,
    pub last_checked_tag: String,
    pub action: ExistingReleaseAction,
    pub replace_confirmed: bool,
    pub message: Option<(bool, String)>,
    pub notes_message: Option<(bool, String)>,
    pub changelog_file: String,
    pub last_release_report: Option<PublishReport>,
}

impl Default for PublishState {
    fn default() -> Self {
        Self {
            project_path: String::new(),
            context_loaded: false,
            context: None,
            context_error: None,
            form: PublishForm::default(),
            existing_state: ExistingState::NotChecked,
            last_checked_repository: String::new(),
            last_checked_tag: String::new(),
            action: ExistingReleaseAction::Cancel,
            replace_confirmed: false,
            message: None,
            notes_message: None,
            changelog_file: "CHANGELOG.md".to_owned(),
            last_release_report: None,
        }
    }
}

impl PublishState {
    /// Setzt den Zustand zurück (z. B. beim Projektwechsel).
    pub fn reset_for_project(&mut self) {
        *self = Self::default();
    }

    /// Lädt Konfiguration, Cargo-Version und Formularwerte für ein Projekt.
    pub fn ensure_context(&mut self, project_path: &str) {
        if self.context_loaded && self.project_path == project_path {
            return;
        }
        self.reset_for_project();
        self.project_path = project_path.to_owned();
        self.context_loaded = true;
        match load_context(Path::new(project_path)) {
            Ok(context) => {
                let project = context.config.project.name.trim().to_owned();
                self.form = PublishForm {
                    repository: context.config.github.repository.trim().to_owned(),
                    tag_name: context.config.render_tag_name(
                        &project,
                        &context.version,
                        &context.target,
                    ),
                    name: context.config.render_release_name(
                        &project,
                        &context.version,
                        &context.target,
                    ),
                    body: context.config.github.body.clone(),
                    draft: context.config.github.draft,
                    prerelease: context.config.github.prerelease,
                    make_latest: context.config.github.make_latest,
                    target_commitish: context.config.github.target_commitish.trim().to_owned(),
                };
                self.context = Some(context);
                self.context_error = None;
            }
            Err(error) => {
                self.context = None;
                self.context_error = Some(error);
            }
        }
    }

    /// Liefert (Konfiguration, Version, Ziel-Triple), sofern geladen.
    pub fn loaded_context(&self) -> Option<(rustbuilder_core::ProjectConfig, String, String)> {
        self.context.as_ref().map(|context| {
            (
                context.config.clone(),
                context.version.clone(),
                context.target.clone(),
            )
        })
    }

    /// Passen die zuletzt geprüften Repository-/Tag-Werte noch zum Formular?
    pub fn check_matches_current_form(&self) -> bool {
        !self.last_checked_repository.is_empty()
            && self.last_checked_repository == self.form.repository.trim()
            && self.last_checked_tag == self.form.tag_name.trim()
    }

    fn current_check_state(&self) -> Option<&ExistingState> {
        if self.check_matches_current_form() {
            Some(&self.existing_state)
        } else {
            None
        }
    }

    fn release_plan(&self) -> Result<rustbuilder_core::ReleasePlan, String> {
        let context = self
            .context
            .as_ref()
            .ok_or_else(|| "Projektdaten sind nicht geladen.".to_owned())?;
        plan_release_with_bins(
            &context.config,
            &context.project_dir,
            &context.binaries,
            &context.version,
            &context.target,
        )
        .map_err(|error| error.to_string())
    }

    /// Baut die Upload-Vorschau aus dem letzten Build oder dem Release-Verzeichnis.
    pub fn preview(
        &self,
        release_root: &str,
        last_release: Option<&ReleaseResult>,
    ) -> Result<ReleasePreview, String> {
        let context = self
            .context
            .as_ref()
            .ok_or_else(|| "Projektdaten sind nicht geladen.".to_owned())?;
        let project = context.config.project.name.trim().to_owned();
        if let Some(result) = last_release.filter(|result| {
            result.project == project
                && result.version == context.version
                && result.target == context.target
        }) {
            let mut assets = Vec::new();
            let mut missing = Vec::new();
            for file in result.upload_files() {
                let Some(name) = file.upload_name.clone() else {
                    continue;
                };
                let exists = file.absolute_path.is_file();
                if !exists {
                    missing.push(name.clone());
                }
                assets.push(PreviewUpload {
                    name,
                    path: file.absolute_path.clone(),
                    size: Some(file.size),
                    kind: file.origin_label(),
                    exists,
                });
            }
            return Ok(ReleasePreview {
                project,
                version: context.version.clone(),
                release_dir: result.release_dir.clone(),
                assets,
                missing,
                from_build: true,
            });
        }

        if release_root.trim().is_empty() {
            return Err("Release-Verzeichnis (release_root) ist nicht konfiguriert.".to_owned());
        }
        let plan = self.release_plan()?;
        let dir = release_dir(Path::new(release_root.trim()), &project, &context.version)
            .map_err(|error| error.to_string())?;
        let mut assets = Vec::new();
        let mut missing = Vec::new();
        let mut push = |name: String, path: PathBuf, kind: &'static str| {
            let size = std::fs::metadata(&path).ok().map(|meta| meta.len());
            let exists = size.is_some();
            if !exists {
                missing.push(name.clone());
            }
            assets.push(PreviewUpload {
                name,
                path,
                size,
                kind,
                exists,
            });
        };
        for file in plan.upload_files() {
            push(
                file.upload_name(),
                dir.join(&file.destination),
                match file.origin {
                    rustbuilder_core::FileOrigin::Executable => "EXE",
                    _ => "Datei",
                },
            );
        }
        if plan.zip {
            push(plan.zip_name.clone(), dir.join(&plan.zip_name), "ZIP");
        }
        push(
            CHECKSUM_FILE.to_owned(),
            dir.join(CHECKSUM_FILE),
            "Prüfsummen",
        );
        Ok(ReleasePreview {
            project,
            version: context.version.clone(),
            release_dir: dir,
            assets,
            missing,
            from_build: false,
        })
    }

    /// Erzeugt die Upload-Liste für die Veröffentlichung.
    pub fn upload_assets(
        &self,
        release_root: &str,
        last_release: Option<&ReleaseResult>,
    ) -> Result<Vec<UploadAsset>, String> {
        let preview = self.preview(release_root, last_release)?;
        if !preview.missing.is_empty() {
            return Err(format!(
                "Folgende Release-Dateien fehlen im Release-Verzeichnis '{}': {}",
                preview.release_dir.display(),
                preview.missing.join(", ")
            ));
        }
        if preview.assets.is_empty() {
            return Err(
                "Es sind keine Dateien zur Veröffentlichung ausgewählt (release.exe_mode, release.files, release.zip)."
                    .to_owned(),
            );
        }
        Ok(preview
            .assets
            .into_iter()
            .map(|asset| UploadAsset::new(asset.name, asset.path, asset.size.unwrap_or(0)))
            .collect())
    }
}

fn load_context(project_dir: &Path) -> Result<PublishContext, String> {
    let config = rustbuilder_core::ProjectConfig::load_from_project(project_dir)
        .map_err(|error| format!("rustbuilder.toml kann nicht geladen werden: {error}"))?;
    let metadata =
        rustbuilder_core::load_cargo_metadata(project_dir).map_err(|error| error.to_string())?;
    let targets = select_build_targets(&metadata, &config.build, &config.project.name)
        .map_err(|error| error.to_string())?;
    let primary_package = targets
        .first()
        .map(|target| target.package.clone())
        .unwrap_or_else(|| config.build.package.clone());
    let package = select_package(&metadata, &primary_package, &config.project.name)
        .map_err(|error| error.to_string())?;
    let manifest = if package.manifest_path.is_empty() {
        project_dir.join("Cargo.toml")
    } else {
        PathBuf::from(&package.manifest_path)
    };
    let version = rustbuilder_core::read_cargo_version(&manifest)
        .or_else(|_| rustbuilder_core::read_cargo_version(project_dir))
        .map_err(|error| error.to_string())?;
    let target = if config.build.target.trim().is_empty() {
        rustbuilder_core::host_target()
    } else {
        config.build.target.trim().to_owned()
    };
    let windows_version = rustbuilder_core::parse_version(&version)
        .map(|parsed| windows_version(&parsed))
        .unwrap_or_default();
    let binaries = targets
        .into_iter()
        .map(|build_target| {
            let exe_path = PathBuf::from(&metadata.target_directory)
                .join(&target)
                .join("release")
                .join(format!("{}.exe", build_target.bin));
            (build_target.bin, exe_path)
        })
        .collect();
    Ok(PublishContext {
        project_dir: project_dir.to_path_buf(),
        config,
        version,
        windows_version,
        target,
        binaries,
    })
}

pub fn show(app: &mut RustBuilderApp, ui: &mut Ui) {
    let palette = theme::palette(ui);
    page_header(
        ui,
        &palette,
        "Veröffentlichung",
        "GitHub-Release prüfen, Vorschau kontrollieren und Assets mit Bestätigung hochladen.",
    );

    let Some(project_path) = app.selected_project.clone() else {
        card(ui, &palette, |ui| {
            section_title(ui, &palette, "Kein Projekt ausgewählt");
            ui.label(
                RichText::new(
                    "Bitte auf der Seite „Übersicht“ oder „Projekte“ ein Projekt auswählen.",
                )
                .color(palette.muted),
            );
        });
        return;
    };
    app.publish.ensure_context(&project_path);

    let last_release = app
        .last_release
        .as_ref()
        .filter(|(path, _)| *path == project_path)
        .map(|(_, result)| result.clone());
    let release_root = app.settings.release_root.clone();
    let token_present = app.token_present;
    let publishing = app.publish_job.is_some();
    let checking_existing = app.existing_job.is_some();
    let publish_progress = app.publish_job.as_ref().map(|job| {
        let progress = job
            .progress
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        (
            progress.percent,
            progress.stage.clone(),
            progress.lines.clone(),
        )
    });

    let mut request_check = false;
    let mut request_publish = false;
    let mut request_cancel = false;
    let mut go_settings = false;
    let mut go_build = false;
    let mut open_dir: Option<PathBuf> = None;

    {
        let state = &mut app.publish;
        egui::ScrollArea::vertical()
            .id_salt("publish_scroll")
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                if let Some(error) = state.context_error.clone() {
                    banner(ui, &palette, BannerKind::Error, &error);
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(
                            "Bitte die Projektkonfiguration auf der Seite „Projekte“ vervollständigen.",
                        )
                        .color(palette.muted),
                    );
                    return;
                }
                let Some(context) = state.context.clone() else {
                    return;
                };
                let preview = state.preview(&release_root, last_release.as_ref());

                // Release-Build-Status.
                card(ui, &palette, |ui| {
                    section_title(ui, &palette, "Release-Build");
                    let project = context.config.project.name.trim().to_owned();
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("{project} v{}", context.version))
                                .strong()
                                .color(palette.text),
                        );
                        badge(
                            ui,
                            &format!("Ziel: {}", context.target),
                            palette.neutral_bg,
                            palette.neutral_fg,
                        );
                        if preview.as_ref().is_ok_and(|preview| preview.from_build) {
                            badge(
                                ui,
                                "Build aus dieser Sitzung",
                                palette.success_bg,
                                palette.success_fg,
                            );
                        }
                    });
                    match &preview {
                        Ok(preview) => {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "Release-Verzeichnis: {}",
                                        preview.release_dir.display()
                                    ))
                                    .size(12.5)
                                    .color(palette.muted),
                                );
                                if ui.small_button("Ordner öffnen").clicked() {
                                    open_dir = Some(preview.release_dir.clone());
                                }
                            });
                            if !preview.from_build {
                                ui.label(
                                    RichText::new(
                                        "Es wird das vorhandene Release-Verzeichnis verwendet. \
                                         Ein neuer Release-Build aktualisiert die Dateien.",
                                    )
                                    .size(12.0)
                                    .color(palette.muted),
                                );
                            }
                            if !preview.missing.is_empty() {
                                ui.add_space(4.0);
                                banner(
                                    ui,
                                    &palette,
                                    BannerKind::Warning,
                                    &format!(
                                        "Fehlende Dateien im Release-Verzeichnis: {}",
                                        preview.missing.join(", ")
                                    ),
                                );
                            }
                            if preview.assets.is_empty() {
                                ui.add_space(4.0);
                                banner(
                                    ui,
                                    &palette,
                                    BannerKind::Warning,
                                    "Es sind keine Dateien zur Veröffentlichung ausgewählt.",
                                );
                            }
                        }
                        Err(error) => {
                            banner(
                                ui,
                                &palette,
                                BannerKind::Warning,
                                &format!("Release-Build bzw. Vorschau nicht verfügbar: {error}"),
                            );
                        }
                    }
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui.add(secondary_button("Release-Build öffnen")).clicked() {
                            go_build = true;
                        }
                        if ui
                            .add(secondary_button("Release-Ordner öffnen"))
                            .clicked()
                        {
                            if let Ok(preview) = &preview {
                                open_dir = Some(preview.release_dir.clone());
                            } else if let Ok(dir) = release_dir(
                                Path::new(release_root.trim()),
                                &project,
                                &context.version,
                            ) {
                                open_dir = Some(dir);
                            }
                        }
                    });
                });
                ui.add_space(10.0);

                // GitHub-Release-Felder.
                card(ui, &palette, |ui| {
                    section_title(ui, &palette, "GitHub-Release-Felder");
                    ui.label(
                        RichText::new(format!(
                            "Repository: {} · Cargo-Version: {} · Windows-Version: {}",
                            if context.config.github.repository.trim().is_empty() {
                                "(nicht konfiguriert)"
                            } else {
                                context.config.github.repository.trim()
                            },
                            context.version,
                            context.windows_version
                        ))
                        .size(12.5)
                        .color(palette.muted),
                    );
                    ui.add_space(4.0);
                    ui.columns(2, |columns| {
                        let left = &mut columns[0];
                        labeled_input(
                            left,
                            &palette,
                            "repository (owner/repo)",
                            &mut state.form.repository,
                            "z. B. wiederda/DiskSize",
                        );
                        labeled_input(
                            left,
                            &palette,
                            "tag_name",
                            &mut state.form.tag_name,
                            "v{version}",
                        );
                        labeled_input(
                            left,
                            &palette,
                            "target_commitish",
                            &mut state.form.target_commitish,
                            "leer = Standard-Branch von GitHub",
                        );
                        let right = &mut columns[1];
                        labeled_input(
                            right,
                            &palette,
                            "name (Release-Titel)",
                            &mut state.form.name,
                            "{project} v{version}",
                        );
                        right.add_space(22.0);
                        right.checkbox(&mut state.form.draft, "Entwurf (draft)");
                        right.checkbox(
                            &mut state.form.prerelease,
                            "Vorabversion (prerelease)",
                        );
                        right.checkbox(
                            &mut state.form.make_latest,
                            "Als neuestes Release markieren (make_latest)",
                        );
                    });
                    ui.add_space(6.0);
                    labeled_multiline(
                        ui,
                        &palette,
                        "body (Release Notes, Markdown)",
                        &mut state.form.body,
                        6,
                        "Release Notes – kann aus Datei oder CHANGELOG geladen werden",
                    );
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui.add(secondary_button("Aus Datei laden…")).clicked()
                            && let Some(path) =
                                pick_file_with_title("Release-Notes-Datei auswählen")
                            {
                                match std::fs::read_to_string(&path) {
                                    Ok(text) => {
                                        state.form.body = text;
                                        state.notes_message = Some((
                                            true,
                                            format!("Release Notes geladen: {}", path.display()),
                                        ));
                                    }
                                    Err(error) => {
                                        state.notes_message = Some((
                                            false,
                                            format!(
                                                "Datei '{}' kann nicht gelesen werden: {error}",
                                                path.display()
                                            ),
                                        ));
                                    }
                                }
                            }
                        ui.label(RichText::new("CHANGELOG:").size(12.5).color(palette.muted));
                        ui.add(
                            TextEdit::singleline(&mut state.changelog_file)
                                .hint_text("CHANGELOG.md")
                                .desired_width(150.0),
                        );
                        if ui
                            .add(secondary_button("Abschnitt aus CHANGELOG laden"))
                            .clicked()
                        {
                            let version = context.version.clone();
                            let project_dir = context.project_dir.clone();
                            match load_release_notes(
                                &project_dir,
                                &state.changelog_file,
                                &version,
                            ) {
                                Ok(text) => {
                                    state.form.body = text;
                                    state.notes_message = Some((
                                        true,
                                        format!(
                                            "Abschnitt für Version {version} aus '{}' geladen. \
                                             Die CHANGELOG-Datei wurde nicht verändert.",
                                            state.changelog_file
                                        ),
                                    ));
                                }
                                Err(error) => {
                                    state.notes_message =
                                        Some((false, error.to_string()));
                                }
                            }
                        }
                    });
                    if let Some((ok, message)) = state.notes_message.clone() {
                        ui.add_space(4.0);
                        banner(
                            ui,
                            &palette,
                            if ok {
                                BannerKind::Success
                            } else {
                                BannerKind::Warning
                            },
                            &message,
                        );
                    }
                    ui.label(
                        RichText::new(
                            "RustBuilder ändert weder CHANGELOG-Dateien noch die Cargo.toml.",
                        )
                        .size(12.0)
                        .color(palette.muted),
                    );
                });
                ui.add_space(10.0);

                // Vorschau.
                card(ui, &palette, |ui| {
                    section_title(ui, &palette, "Vorschau vor dem Upload");
                    if let Ok(preview) = &preview {
                        let project = preview.project.clone();
                        let version = preview.version.clone();
                        let rendered_tag = render_preview(
                            &state.form.tag_name,
                            &project,
                            &version,
                            &context.target,
                        );
                        let rendered_name = render_preview(
                            &state.form.name,
                            &project,
                            &version,
                            &context.target,
                        );
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(format!(
                                "Release: {rendered_name} · Tag: {rendered_tag} · \
                                 Entwurf: {} · Vorabversion: {} · Neuestes: {}",
                                yes_no(state.form.draft),
                                yes_no(state.form.prerelease),
                                yes_no(state.form.make_latest)
                            ))
                            .size(13.0)
                            .color(palette.text),
                        );
                        ui.add_space(6.0);
                        egui::Grid::new("upload_preview_grid")
                            .num_columns(4)
                            .striped(true)
                            .spacing([14.0, 5.0])
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new("Asset-Name").size(12.0).color(palette.muted),
                                );
                                ui.label(RichText::new("Art").size(12.0).color(palette.muted));
                                ui.label(
                                    RichText::new("Größe").size(12.0).color(palette.muted),
                                );
                                ui.label(
                                    RichText::new("Status").size(12.0).color(palette.muted),
                                );
                                ui.end_row();
                                for asset in &preview.assets {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&asset.name)
                                                .monospace()
                                                .size(12.5)
                                                .color(palette.text),
                                        )
                                        .wrap(),
                                    );
                                    ui.label(
                                        RichText::new(asset.kind)
                                            .size(12.5)
                                            .color(palette.muted),
                                    );
                                    ui.label(
                                        RichText::new(
                                            asset
                                                .size
                                                .map(format_size)
                                                .unwrap_or_else(|| "unbekannt".to_owned()),
                                        )
                                        .size(12.5)
                                        .color(palette.text),
                                    );
                                    if asset.exists {
                                        ui.label(
                                            RichText::new("vorhanden")
                                                .size(12.5)
                                                .color(palette.success_fg),
                                        );
                                    } else {
                                        ui.label(
                                            RichText::new("fehlt")
                                                .size(12.5)
                                                .color(palette.error_fg),
                                        );
                                    }
                                    ui.end_row();
                                }
                            });
                        if !state.form.body.trim().is_empty() {
                            ui.add_space(6.0);
                            ui.collapsing("Release Notes (body) anzeigen", |ui| {
                                code_block(ui, &palette, state.form.body.trim());
                            });
                        }
                    } else if let Err(error) = &preview {
                        banner(
                            ui,
                            &palette,
                            BannerKind::Warning,
                            &format!("Vorschau nicht verfügbar: {error}"),
                        );
                    }
                });
                ui.add_space(10.0);

                // Prüfung bestehender Releases.
                card(ui, &palette, |ui| {
                    section_title(ui, &palette, "Bestehende GitHub-Releases");
                    ui.label(
                        RichText::new(
                            "Vor dem Upload prüft RustBuilder, ob für Repository und Tag bereits \
                             ein Release existiert. Es werden niemals ungefragt Releases oder \
                             Assets überschrieben.",
                        )
                        .size(12.5)
                        .color(palette.muted),
                    );
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(
                                !checking_existing && !publishing,
                                accent_button(&palette, "GitHub-Release-Status prüfen"),
                            )
                            .clicked()
                        {
                            request_check = true;
                        }
                        if checking_existing {
                            ui.spinner();
                            ui.label(
                                RichText::new("Prüfung läuft …").color(palette.accent),
                            );
                        }
                        if !token_present {
                            ui.label(
                                RichText::new(
                                    "Hinweis: Ohne Token sind nur öffentliche Repositorys lesbar.",
                                )
                                .size(12.0)
                                .color(palette.muted),
                            );
                        }
                    });
                    ui.add_space(6.0);

                    let form_changed_after_check = !state.last_checked_repository.is_empty()
                        && !state.check_matches_current_form();
                    if form_changed_after_check {
                        banner(
                            ui,
                            &palette,
                            BannerKind::Info,
                            "Repository oder Tag wurden seit der letzten Prüfung geändert. Bitte \
                             den Release-Status erneut prüfen.",
                        );
                        ui.add_space(6.0);
                    }

                    match state.current_check_state() {
                        Some(ExistingState::NotChecked) | None => {
                            if !form_changed_after_check {
                                banner(
                                    ui,
                                    &palette,
                                    BannerKind::Info,
                                    "Noch nicht geprüft. Bitte den GitHub-Release-Status prüfen, \
                                     bevor veröffentlicht wird.",
                                );
                            }
                        }
                        Some(ExistingState::Checking) => {
                            banner(
                                ui,
                                &palette,
                                BannerKind::Info,
                                "Prüfung auf GitHub läuft …",
                            );
                        }
                        Some(ExistingState::NoneFound) => {
                            banner(
                                ui,
                                &palette,
                                BannerKind::Success,
                                &format!(
                                    "Für Tag '{}' existiert noch kein Release. Ein neues Release \
                                     wird erstellt und alle Assets werden hochgeladen.",
                                    state.last_checked_tag
                                ),
                            );
                        }
                        Some(ExistingState::Error(error)) => {
                            banner(
                                ui,
                                &palette,
                                BannerKind::Error,
                                &format!("GitHub-Prüfung fehlgeschlagen: {error}"),
                            );
                        }
                        Some(ExistingState::Found(release)) => {
                            let release = release.clone();
                            ui.add_space(4.0);
                            sub_card(ui, &palette, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "Bestehendes Release gefunden: {} (Tag '{}', ID {})",
                                            release.display_name(),
                                            release.tag_name,
                                            release.id
                                        ))
                                        .strong()
                                        .color(palette.warn_fg),
                                    );
                                    if let Some(url) = &release.html_url {
                                        ui.hyperlink_to("Auf GitHub öffnen", url);
                                    }
                                });
                                if !release.assets.is_empty() {
                                    ui.add_space(2.0);
                                    ui.label(
                                        RichText::new("Vorhandene Assets:").strong().color(palette.text),
                                    );
                                    for asset in &release.assets {
                                        ui.label(
                                            RichText::new(format!(
                                                "• {} ({})",
                                                asset.name,
                                                format_size(asset.size)
                                            ))
                                            .size(12.5)
                                            .color(palette.muted),
                                        );
                                    }
                                } else {
                                    ui.label(
                                        RichText::new("Das bestehende Release hat noch keine Assets.")
                                            .size(12.5)
                                            .color(palette.muted),
                                    );
                                }
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new("Aktion für das bestehende Release wählen:")
                                        .strong()
                                        .color(palette.text),
                                );
                                for option in ExistingReleaseAction::ALL {
                                    ui.radio_value(&mut state.action, option, option.label());
                                }
                                ui.label(
                                    RichText::new(
                                        "„Aktualisieren“ ändert nur Name, Text, Entwurfs-/Vorab-\
                                         Flags und target_commitish. „Neue Assets hinzufügen“ lädt \
                                         nur fehlende Dateien hoch. „Vorhandene Assets ersetzen“ \
                                         löscht gleichnamige Assets und lädt sie neu hoch.",
                                    )
                                    .size(12.0)
                                    .color(palette.muted),
                                );
                                if state.action == ExistingReleaseAction::ReplaceAssets {
                                    ui.add_space(4.0);
                                    ui.checkbox(
                                        &mut state.replace_confirmed,
                                        "Ich bestätige ausdrücklich: Gleichnamige Assets im \
                                         bestehenden Release dürfen gelöscht und ersetzt werden.",
                                    );
                                }
                                if state.action == ExistingReleaseAction::Cancel {
                                    ui.add_space(4.0);
                                    banner(
                                        ui,
                                        &palette,
                                        BannerKind::Info,
                                        "Mit „Vorgang abbrechen“ wird nichts auf GitHub verändert.",
                                    );
                                }
                            });
                        }
                    }
                });
                ui.add_space(10.0);

                // Veröffentlichen.
                card(ui, &palette, |ui| {
                    section_title(ui, &palette, "Auf GitHub veröffentlichen");
                    let mut blockers: Vec<String> = Vec::new();
                    match &preview {
                        Err(error) => blockers.push(error.clone()),
                        Ok(preview) => {
                            if !preview.missing.is_empty() {
                                blockers.push(format!(
                                    "Fehlende Release-Dateien: {}",
                                    preview.missing.join(", ")
                                ));
                            }
                            if preview.assets.is_empty() {
                                blockers.push(
                                    "Keine Dateien zur Veröffentlichung ausgewählt.".to_owned(),
                                );
                            }
                        }
                    }
                    if !token_present {
                        blockers.push(
                            "Kein GitHub-Token gespeichert – bitte unter „Einstellungen“ hinterlegen."
                                .to_owned(),
                        );
                    }
                    if state.form.repository.trim().is_empty()
                        || !rustbuilder_core::is_valid_repository(&state.form.repository)
                    {
                        blockers.push(
                            "repository muss die Form 'owner/repo' haben.".to_owned(),
                        );
                    }
                    if state.form.tag_name.trim().is_empty() {
                        blockers.push("tag_name darf nicht leer sein.".to_owned());
                    }
                    if state.form.name.trim().is_empty() {
                        blockers.push("name darf nicht leer sein.".to_owned());
                    }
                    match state.current_check_state() {
                        None if state.last_checked_repository.is_empty() => blockers.push(
                            "GitHub-Release-Status wurde noch nicht geprüft.".to_owned(),
                        ),
                        None => blockers.push(
                            "Repository oder Tag wurden geändert – bitte Release-Status erneut \
                             prüfen."
                                .to_owned(),
                        ),
                        Some(ExistingState::NotChecked) => blockers.push(
                            "GitHub-Release-Status wurde noch nicht geprüft.".to_owned(),
                        ),
                        Some(ExistingState::Checking) => {
                            blockers.push("Prüfung des Release-Status läuft noch.".to_owned())
                        }
                        Some(ExistingState::Error(error)) => blockers.push(format!(
                            "GitHub-Prüfung ist fehlgeschlagen: {error}"
                        )),
                        Some(ExistingState::NoneFound) => {}
                        Some(ExistingState::Found(_)) => {
                            match state.action {
                                ExistingReleaseAction::Cancel => blockers.push(
                                    "Für das bestehende Release ist „Vorgang abbrechen“ gewählt."
                                        .to_owned(),
                                ),
                                ExistingReleaseAction::ReplaceAssets
                                    if !state.replace_confirmed =>
                                {
                                    blockers.push(
                                        "Das Ersetzen vorhandener Assets muss ausdrücklich \
                                         bestätigt werden."
                                            .to_owned(),
                                    );
                                }
                                _ => {}
                            }
                        }
                    }
                    if publishing {
                        blockers.push("Eine Veröffentlichung läuft bereits.".to_owned());
                    }

                    if !token_present {
                        ui.add_space(2.0);
                        banner(
                            ui,
                            &palette,
                            BannerKind::Warning,
                            "Kein GitHub-Token gespeichert. Tokens werden ausschließlich in der \
                             Windows-Anmeldeinformationsverwaltung oder einer Umgebungsvariable \
                             gehalten – niemals in Projektdateien, Logs oder Release-Verzeichnissen.",
                        );
                        ui.add_space(4.0);
                        if ui.add(secondary_button("Zu den Einstellungen")).clicked() {
                            go_settings = true;
                        }
                    }

                    if let Some((ok, message)) = state.message.clone() {
                        ui.add_space(4.0);
                        banner(
                            ui,
                            &palette,
                            if ok {
                                BannerKind::Success
                            } else {
                                BannerKind::Info
                            },
                            &message,
                        );
                    }
                    if let Some(report) = &state.last_release_report {
                        ui.add_space(4.0);
                        sub_card(ui, &palette, |ui| {
                            ui.label(
                                RichText::new(if report.created {
                                    "Neues Release erstellt"
                                } else {
                                    "Bestehendes Release aktualisiert"
                                })
                                .strong()
                                .color(palette.success_fg),
                            );
                            if !report.deleted.is_empty() {
                                ui.label(
                                    RichText::new(format!(
                                        "Ersetzte (gelöschte) Assets: {}",
                                        report.deleted.join(", ")
                                    ))
                                    .size(12.5)
                                    .color(palette.muted),
                                );
                            }
                            if !report.uploaded.is_empty() {
                                ui.label(
                                    RichText::new(format!(
                                        "Hochgeladen: {}",
                                        report.uploaded.join(", ")
                                    ))
                                    .size(12.5)
                                    .color(palette.muted),
                                );
                            }
                            if !report.skipped.is_empty() {
                                ui.label(
                                    RichText::new(format!(
                                        "Übersprungen (bereits vorhanden): {}",
                                        report.skipped.join(", ")
                                    ))
                                    .size(12.5)
                                    .color(palette.muted),
                                );
                            }
                            if let Some(release) = &report.release
                                && let Some(url) = &release.html_url {
                                    ui.hyperlink_to("Release auf GitHub öffnen", url);
                                }
                        });
                    }

                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(
                                blockers.is_empty() && !publishing,
                                accent_button(&palette, "Auf GitHub veröffentlichen"),
                            )
                            .clicked()
                        {
                            request_publish = true;
                        }
                        if publishing
                            && ui
                                .add(danger_button(&palette, "Veröffentlichung abbrechen"))
                                .clicked()
                            {
                                request_cancel = true;
                            }
                    });
                    if !blockers.is_empty() {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("Voraussetzungen für die Veröffentlichung:")
                                .size(12.5)
                                .color(palette.muted),
                        );
                        for blocker in &blockers {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("• {blocker}"))
                                        .size(12.5)
                                        .color(palette.muted),
                                )
                                .wrap(),
                            );
                        }
                    }
                    if let Some((percent, stage, lines)) = &publish_progress {
                        ui.add_space(8.0);
                        ui.add(
                            egui::ProgressBar::new(f32::from(*percent) / 100.0)
                                .show_percentage()
                                .text(stage.clone()),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("Ausgabe der Veröffentlichung")
                                .size(12.5)
                                .strong()
                                .color(palette.text),
                        );
                        egui::ScrollArea::vertical()
                            .id_salt("publish_output_scroll")
                            .max_height(180.0)
                            .auto_shrink([false, true])
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                code_block(ui, &palette, &lines.join("\n"));
                            });
                    }
                });
                ui.add_space(16.0);
            });
    }

    if request_check {
        app.start_existing_check();
    }
    if request_publish {
        app.start_publish();
    }
    if request_cancel {
        app.cancel_publish();
    }
    if go_settings {
        app.navigate(Page::Settings);
    }
    if go_build {
        app.navigate(Page::Build);
    }
    if let Some(directory) = open_dir
        && let Err(error) = crate::ui::open_directory(&directory)
    {
        app.log_warn(&error);
        app.publish.message = Some((false, error));
    }
}

fn yes_no(value: bool) -> &'static str {
    if value { "Ja" } else { "Nein" }
}

fn render_preview(template: &str, project: &str, version: &str, target: &str) -> String {
    rustbuilder_core::render_template(template.trim(), project, version, target)
}
