//! Projektverwaltung und Editor für `rustbuilder.toml`.

use crate::app::RustBuilderApp;
use crate::ui::theme::{self, Palette};
use crate::ui::{
    BannerKind, accent_button, badge, banner, card, field_label, key_value, labeled_input,
    labeled_multiline, page_header, secondary_button, section_title, sub_card,
};
use eframe::egui::{self, Align, Layout, RichText, TextEdit, Ui};
use rust_core_gui::file_select::{pick_file_with_title, pick_folder_with_title};
use rustbuilder_core::{
    BuildTarget, CargoMetadata, CargoPackage, FileMode, IconInfo, ProjectConfig, ProjectVersion,
    ReleaseFile, VersionChangeRequest, VersionSource, WindowsFileInfo, change_project_version,
    config, ensure_project_config_ignored, inspect_icon, load_cargo_metadata,
    normalize_project_path, resolve_project_version, same_path, select_build_targets,
    windows_file_info, windows_version,
};
use std::path::{Path, PathBuf};

/// Offene, noch nicht bestätigte Versionsänderung.
#[derive(Debug, Clone)]
pub struct PendingVersionChange {
    pub request: VersionChangeRequest,
    pub current: String,
    pub target: String,
    pub manifest_path: PathBuf,
    pub source: VersionSource,
}

/// Zustand der eigenständigen Versionsänderung in der Projektansicht.
#[derive(Debug, Clone, Default)]
pub struct VersionChangeUi {
    pub manual_version: String,
    pub pending: Option<PendingVersionChange>,
    pub error: Option<String>,
    pub success: Option<String>,
}

/// Bearbeitungszustand der Projektkonfiguration.
#[derive(Debug, Clone)]
pub struct ProjectEditor {
    pub project_path: String,
    pub config: ProjectConfig,
    pub saved_config: ProjectConfig,
    pub exists: bool,
    pub metadata: Option<CargoMetadata>,
    pub metadata_error: Option<String>,
    pub version: Option<String>,
    pub version_info: Option<ProjectVersion>,
    pub version_error: Option<String>,
    pub version_change: VersionChangeUi,
    pub message: Option<(bool, String)>,
    pub pick_error: Option<String>,
}

impl ProjectEditor {
    /// Öffnet die Konfiguration eines Projekts. Existiert noch keine
    /// `rustbuilder.toml`, wird eine Startkonfiguration im Speicher vorbereitet.
    pub fn open(project_path: &str) -> std::result::Result<Self, String> {
        let dir = Path::new(project_path);
        if !dir.is_dir() {
            return Err(format!(
                "Projektverzeichnis '{}' existiert nicht",
                dir.display()
            ));
        }
        let (metadata, metadata_error) = match load_cargo_metadata(dir) {
            Ok(metadata) => (Some(metadata), None),
            Err(error) => (None, Some(error.to_string())),
        };
        let (config, exists) = if ProjectConfig::exists(dir) {
            let config = ProjectConfig::load_from_project(dir)
                .map_err(|error| format!("rustbuilder.toml kann nicht gelesen werden: {error}"))?;
            (config, true)
        } else {
            let mut config = starter_config(dir, metadata.as_ref());
            if config.project.name.trim().is_empty() {
                config.project.name = directory_name(dir);
            }
            (config, false)
        };
        let (version_info, version, version_error) = match metadata {
            Some(_) => {
                match resolve_project_version(dir, &config.build.package, &config.project.name) {
                    Ok(info) => {
                        let version = info.version.clone();
                        (Some(info), Some(version), None)
                    }
                    Err(error) => (None, None, Some(error.to_string())),
                }
            }
            None => (None, None, None),
        };
        Ok(Self {
            project_path: project_path.to_owned(),
            saved_config: config.clone(),
            config,
            exists,
            metadata,
            metadata_error,
            version,
            version_info,
            version_error,
            version_change: VersionChangeUi::default(),
            message: None,
            pick_error: None,
        })
    }

    /// Legt eine Startkonfiguration an, sofern noch keine existiert.
    /// Liefert `true`, wenn eine neue Datei geschrieben wurde.
    pub fn create_starter(project_dir: &Path) -> std::result::Result<bool, String> {
        if ProjectConfig::exists(project_dir) {
            return Ok(false);
        }
        let metadata = load_cargo_metadata(project_dir).map_err(|error| error.to_string())?;
        let mut config = starter_config(project_dir, Some(&metadata));
        if config.project.name.trim().is_empty() {
            config.project.name = directory_name(project_dir);
        }
        config
            .save_to_project(project_dir)
            .map_err(|error| format!("rustbuilder.toml kann nicht gespeichert werden: {error}"))?;
        Ok(true)
    }

    pub fn is_dirty(&self) -> bool {
        self.config != self.saved_config
    }

    pub fn project_dir(&self) -> &Path {
        Path::new(&self.project_path)
    }

    pub fn save(&mut self) -> std::result::Result<(), String> {
        self.config
            .save_to_project(self.project_dir())
            .map_err(|error| format!("rustbuilder.toml kann nicht gespeichert werden: {error}"))?;
        self.saved_config = self.config.clone();
        self.exists = true;
        Ok(())
    }

    pub fn reload_version(&mut self) {
        match resolve_project_version(
            self.project_dir(),
            &self.config.build.package,
            &self.config.project.name,
        ) {
            Ok(info) => {
                self.version = Some(info.version.clone());
                self.version_info = Some(info);
                self.version_error = None;
            }
            Err(error) => {
                self.version = None;
                self.version_info = None;
                self.version_error = Some(error.to_string());
            }
        }
    }

    /// Alle erkannten ausführbaren Ziele aller Workspace-Pakete.
    pub fn all_build_targets(&self) -> Vec<BuildTarget> {
        let Some(metadata) = &self.metadata else {
            return Vec::new();
        };
        metadata
            .packages
            .iter()
            .flat_map(|package| {
                package
                    .targets
                    .iter()
                    .filter(|target| target.is_binary())
                    .map(move |target| BuildTarget {
                        package: package.name.clone(),
                        bin: target.name.clone(),
                    })
            })
            .collect()
    }

    /// Tatsächlich wirksame Build-Ziele (über `build.targets`, `build.bins`
    /// oder `build.bin`). Fällt bei unvollständigen Angaben auf die explizit
    /// konfigurierten Ziele zurück, damit der Editor die Auswahl anzeigen kann.
    pub fn effective_build_targets(&self) -> Vec<BuildTarget> {
        if let Some(metadata) = &self.metadata
            && let Ok(targets) =
                select_build_targets(metadata, &self.config.build, &self.config.project.name)
        {
            return targets;
        }
        if !self.config.build.targets.is_empty() {
            return self
                .config
                .build
                .targets
                .iter()
                .map(|target| BuildTarget {
                    package: target.package.trim().to_owned(),
                    bin: target.bin.trim().to_owned(),
                })
                .filter(|target| !target.package.is_empty() && !target.bin.is_empty())
                .collect();
        }
        let package = self.config.build.package.trim();
        let bins: Vec<String> = if !self.config.build.bins.is_empty() {
            self.config
                .build
                .bins
                .iter()
                .map(|bin| bin.trim().to_owned())
                .filter(|bin| !bin.is_empty())
                .collect()
        } else if !self.config.build.bin.trim().is_empty() {
            vec![self.config.build.bin.trim().to_owned()]
        } else {
            Vec::new()
        };
        if !package.is_empty() && !bins.is_empty() {
            return bins
                .into_iter()
                .map(|bin| BuildTarget {
                    package: package.to_owned(),
                    bin,
                })
                .collect();
        }
        // Ohne Paketangabe (z. B. direkt nach dem Öffnen) die expliziten
        // Ziele trotzdem anzeigen.
        if !self.config.build.bins.is_empty() {
            return self
                .config
                .build
                .bins
                .iter()
                .map(|bin| bin.trim().to_owned())
                .filter(|bin| !bin.is_empty())
                .map(|bin| BuildTarget {
                    package: String::new(),
                    bin,
                })
                .collect();
        }
        Vec::new()
    }

    /// Ermittelt das erste tatsächliche Build-Ziel (Binary) für die Anzeige der
    /// automatisch abgeleiteten Windows-Dateiinformationen.
    pub fn effective_bin_name(&self) -> String {
        self.effective_build_targets()
            .into_iter()
            .next()
            .map(|target| target.bin)
            .unwrap_or_else(|| self.config.build.bin.trim().to_owned())
    }

    /// Alle tatsächlich zu bauenden Build-Zielnamen.
    pub fn effective_bin_names(&self) -> Vec<String> {
        let names: Vec<String> = self
            .effective_build_targets()
            .into_iter()
            .map(|target| target.bin)
            .collect();
        if !names.is_empty() {
            return names;
        }
        let single = self.effective_bin_name();
        if single.is_empty() {
            Vec::new()
        } else {
            vec![single]
        }
    }

    /// Vollständige Windows-Dateiinformationen für die Anzeige.
    pub fn windows_info(&self) -> Option<WindowsFileInfo> {
        let version = self.version.as_deref()?;
        windows_file_info(
            self.project_dir(),
            &self.config.windows,
            version,
            &self.effective_bin_name(),
        )
        .ok()
    }

    pub fn package_names(&self) -> Vec<String> {
        self.metadata
            .as_ref()
            .map(|metadata| {
                metadata
                    .packages
                    .iter()
                    .map(|package| package.name.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn bin_names(&self) -> Vec<String> {
        let Some(metadata) = &self.metadata else {
            return Vec::new();
        };
        let package = metadata
            .packages
            .iter()
            .find(|package| package.name == self.config.build.package.trim())
            .or_else(|| {
                if metadata.packages.len() == 1 {
                    metadata.packages.first()
                } else {
                    None
                }
            });
        package
            .map(|package| {
                package
                    .targets
                    .iter()
                    .filter(|target| target.is_binary())
                    .map(|target| target.name.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn validation_issues(&self) -> Vec<String> {
        self.config.validate(self.project_dir())
    }
}

fn directory_name(dir: &Path) -> String {
    dir.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("Projekt")
        .to_owned()
}

fn choose_default_package<'a>(
    metadata: &'a CargoMetadata,
    project_dir: &Path,
) -> Option<&'a CargoPackage> {
    let has_bin = |package: &&CargoPackage| package.targets.iter().any(|target| target.is_binary());
    if let Some(package) = metadata.packages.iter().find(|package| {
        has_bin(package)
            && Path::new(&package.manifest_path)
                .parent()
                .is_some_and(|parent| same_directory(parent, project_dir))
    }) {
        return Some(package);
    }
    let dir_name = directory_name(project_dir);
    if let Some(package) = metadata
        .packages
        .iter()
        .find(|package| has_bin(package) && package.name.eq_ignore_ascii_case(&dir_name))
    {
        return Some(package);
    }
    if metadata.packages.len() == 1 {
        return metadata.packages.first();
    }
    metadata
        .packages
        .iter()
        .find(has_bin)
        .or_else(|| metadata.packages.first())
}

fn same_directory(a: &Path, b: &Path) -> bool {
    same_path(&normalize_project_path(a), &normalize_project_path(b))
}

fn starter_config(project_dir: &Path, metadata: Option<&CargoMetadata>) -> ProjectConfig {
    let mut package_name = String::new();
    let mut bin_name = String::new();
    if let Some(metadata) = metadata
        && let Some(package) = choose_default_package(metadata, project_dir)
    {
        package_name = package.name.clone();
        let bins: Vec<&str> = package
            .targets
            .iter()
            .filter(|target| target.is_binary())
            .map(|target| target.name.as_str())
            .collect();
        if let [single] = bins.as_slice() {
            bin_name = (*single).to_owned();
        } else if !bins.is_empty() {
            bin_name = bins[0].to_owned();
        }
    }
    let mut config = ProjectConfig::starter(project_dir, &package_name, &bin_name);
    if let Some(metadata) = metadata
        && let Some(package) = choose_default_package(metadata, project_dir)
    {
        let bins: Vec<String> = package
            .targets
            .iter()
            .filter(|target| target.is_binary())
            .map(|target| target.name.clone())
            .collect();
        if bins.len() > 1 {
            config.build.bins = bins;
        }
    }
    if config.project.name.trim().is_empty() {
        config.project.name = directory_name(project_dir);
    }
    config
}

enum ListAction {
    Select(String),
    Remove(String),
}

enum EditorAction {
    Saved,
    SelectProject(String),
    VersionChanged(String),
}

pub fn show(app: &mut RustBuilderApp, ui: &mut Ui) {
    let palette = theme::palette(ui);
    page_header(
        ui,
        &palette,
        "Projekte",
        "Cargo-Projekte registrieren und die RustBuilder-Konfiguration je Projekt bearbeiten.",
    );

    if let Some((ok, message)) = app.project_message.clone() {
        banner(
            ui,
            &palette,
            if ok {
                BannerKind::Success
            } else {
                BannerKind::Error
            },
            &message,
        );
        ui.add_space(6.0);
    }

    add_project_card(app, ui, &palette);
    ui.add_space(10.0);

    let mut actions = Vec::new();
    let mut editor_actions = Vec::new();
    let width = ui.available_width();
    if width >= 880.0 {
        ui.horizontal_top(|ui| {
            let height = ui.available_height().max(240.0);
            ui.allocate_ui_with_layout(
                egui::vec2(250.0, height),
                Layout::top_down(Align::LEFT),
                |ui| {
                    project_list(app, ui, &palette, &mut actions);
                },
            );
            ui.separator();
            ui.vertical(|ui| {
                ui.set_min_width(ui.available_width());
                editor_area(app, ui, &palette, &mut editor_actions);
            });
        });
    } else {
        project_list(app, ui, &palette, &mut actions);
        ui.add_space(10.0);
        editor_area(app, ui, &palette, &mut editor_actions);
    }

    for action in actions {
        match action {
            ListAction::Select(path) => {
                app.select_project(&path);
                app.ensure_editor();
            }
            ListAction::Remove(path) => remove_project(app, &path),
        }
    }
    for action in editor_actions {
        match action {
            EditorAction::Saved => {
                app.log_info(&format!(
                    "Projektkonfiguration gespeichert: {}",
                    app.selected_project.as_deref().unwrap_or("unbekannt")
                ));
                app.project_message =
                    Some((true, "Projektkonfiguration wurde gespeichert.".to_owned()));
                if app.status_job.is_none() {
                    app.start_status_check();
                }
            }
            EditorAction::SelectProject(path) => {
                app.select_project(&path);
                app.ensure_editor();
            }
            EditorAction::VersionChanged(message) => {
                app.log_info(&message);
                app.project_message = Some((true, message));
                if app.status_job.is_none() {
                    app.start_status_check();
                }
            }
        }
    }
}

fn remove_project(app: &mut RustBuilderApp, path: &str) {
    if app.settings.remove_project(Path::new(path)) {
        let _ = app.settings.save(&config::settings_path());
        app.log_info(&format!(
            "Projekt aus der Liste entfernt (Dateien bleiben unverändert): {path}"
        ));
        app.statuses.remove(path);
        app.project_message = Some((
            true,
            format!("Projekt wurde aus der Liste entfernt: {path}"),
        ));
        if app
            .selected_project
            .as_deref()
            .is_some_and(|selected| same_path(selected, path))
        {
            app.selected_project = app.settings.projects.first().cloned();
            app.editor = None;
            app.editor_error = None;
            app.publish.reset_for_project();
            app.build_message = None;
            app.ensure_editor();
        }
    }
}

fn add_project_card(app: &mut RustBuilderApp, ui: &mut Ui, palette: &Palette) {
    card(ui, palette, |ui| {
        section_title(ui, palette, "Projekt hinzufügen");
        ui.label(
            RichText::new(
                "Verzeichnis mit einer Cargo.toml auswählen. Fehlt eine rustbuilder.toml, wird \
                 automatisch eine Startkonfiguration angelegt. Es werden keine Dateien außerhalb \
                 dieser Konfiguration verändert.",
            )
            .size(12.5)
            .color(palette.muted),
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 210.0).max(180.0);
            ui.add(
                TextEdit::singleline(&mut app.new_project_path)
                    .hint_text(r"C:\Pfad\zu\meinem\RustProjekt")
                    .desired_width(width),
            );
            if ui.add(secondary_button("Ordner wählen…")).clicked()
                && let Some(folder) = pick_folder_with_title("Projektverzeichnis auswählen")
            {
                app.new_project_path = normalize_project_path(&folder);
            }
            if ui.add(accent_button(palette, "Hinzufügen")).clicked() {
                add_project_from_input(app);
            }
        });
    });
}

fn add_project_from_input(app: &mut RustBuilderApp) {
    let text = app.new_project_path.trim().trim_matches('"').to_owned();
    if text.is_empty() {
        app.project_message = Some((false, "Bitte ein Projektverzeichnis angeben.".to_owned()));
        return;
    }
    let dir = PathBuf::from(&text);
    if !dir.is_dir() {
        app.project_message = Some((
            false,
            format!("Verzeichnis '{}' existiert nicht.", dir.display()),
        ));
        return;
    }
    if !dir.join("Cargo.toml").is_file() {
        app.project_message = Some((
            false,
            format!(
                "'{}' enthält keine Cargo.toml und ist daher kein Cargo-Projekt.",
                dir.display()
            ),
        ));
        return;
    }
    let normalized = normalize_project_path(&dir);
    let added = app.settings.add_project(Path::new(&normalized));
    if !added {
        let mut message = format!("Projekt ist bereits registriert: {normalized}");
        ignore_project_config(app, &normalized, &mut message);
        app.project_message = Some((true, message));
        app.select_project(&normalized);
        app.ensure_editor();
        return;
    }
    if let Err(error) = app.settings.save(&config::settings_path()) {
        app.settings.remove_project(Path::new(&normalized));
        app.project_message = Some((
            false,
            format!("Einstellungen konnten nicht gespeichert werden: {error}"),
        ));
        return;
    }
    app.log_info(&format!("Projekt hinzugefügt: {normalized}"));
    let mut message = format!("Projekt hinzugefügt: {normalized}");
    ignore_project_config(app, &normalized, &mut message);
    match ProjectEditor::create_starter(Path::new(&normalized)) {
        Ok(true) => {
            message.push_str(" · Startkonfiguration rustbuilder.toml angelegt");
            app.log_info(&format!(
                "Startkonfiguration rustbuilder.toml angelegt: {normalized}"
            ));
        }
        Ok(false) => {}
        Err(error) => {
            message.push_str(&format!(" · Hinweis: {error}"));
            app.log_warn(&format!("Startkonfiguration nicht angelegt: {error}"));
        }
    }
    app.project_message = Some((true, message));
    app.new_project_path.clear();
    app.selected_project = Some(normalized);
    app.editor = None;
    app.publish.reset_for_project();
    app.ensure_editor();
    if app.status_job.is_none() {
        app.start_status_check();
    }
}

/// Trägt `rustbuilder.toml` in eine vorhandene `.gitignore` des Projekts ein
/// und ergänzt die Hinweismeldung sowie das Protokoll.
fn ignore_project_config(app: &mut RustBuilderApp, project_dir: &str, message: &mut String) {
    match ensure_project_config_ignored(Path::new(project_dir)) {
        Ok(true) => {
            message.push_str(" · rustbuilder.toml in .gitignore aufgenommen");
            app.log_info(&format!(
                "rustbuilder.toml in .gitignore aufgenommen: {project_dir}"
            ));
        }
        Ok(false) => {}
        Err(error) => {
            message.push_str(&format!(
                " · Hinweis: .gitignore nicht aktualisiert: {error}"
            ));
            app.log_warn(&format!(".gitignore nicht aktualisiert: {error}"));
        }
    }
}

fn project_list(
    app: &RustBuilderApp,
    ui: &mut Ui,
    palette: &Palette,
    actions: &mut Vec<ListAction>,
) {
    section_title(ui, palette, "Registrierte Projekte");
    let count = app.settings.projects.len();
    ui.label(
        RichText::new(format!("{count} Projekt(e)"))
            .size(12.5)
            .color(palette.muted),
    );
    ui.add_space(4.0);
    if count == 0 {
        ui.label(
            RichText::new("Noch keine Projekte hinzugefügt.")
                .size(13.0)
                .color(palette.muted),
        );
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("project_list_scroll")
        .auto_shrink([false; 2])
        .show(ui, |ui| {
            for path in &app.settings.projects {
                let selected = app
                    .selected_project
                    .as_deref()
                    .is_some_and(|current| same_path(current, path));
                let name = app
                    .status_for(path)
                    .map(|status| status.project_name.clone())
                    .unwrap_or_else(|| directory_name(Path::new(path)));
                let fill = if selected {
                    palette.accent_soft
                } else {
                    palette.card
                };
                egui::Frame::new()
                    .fill(fill)
                    .stroke(egui::Stroke::new(
                        1.0,
                        if selected {
                            palette.accent
                        } else {
                            palette.border
                        },
                    ))
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let label =
                            egui::Button::new(RichText::new(&name).strong().color(if selected {
                                palette.accent
                            } else {
                                palette.text
                            }))
                            .fill(egui::Color32::TRANSPARENT)
                            .stroke(egui::Stroke::NONE)
                            .wrap();
                        if ui.add(label).clicked() {
                            actions.push(ListAction::Select(path.clone()));
                        }
                        ui.add(
                            egui::Label::new(RichText::new(path).size(11.0).color(palette.muted))
                                .wrap(),
                        );
                        if let Some(status) = app.status_for(path)
                            && !status.flags.is_empty()
                        {
                            let first = status.flags[0];
                            let (bg, fg) = crate::ui::flag_colors(first, palette);
                            badge(ui, first.label(), bg, fg);
                        }
                        if ui.small_button("Aus Liste entfernen").clicked() {
                            actions.push(ListAction::Remove(path.clone()));
                        }
                    });
                ui.add_space(6.0);
            }
        });
}

fn editor_area(
    app: &mut RustBuilderApp,
    ui: &mut Ui,
    palette: &Palette,
    actions: &mut Vec<EditorAction>,
) {
    if app.selected_project.is_none() {
        card(ui, palette, |ui| {
            section_title(ui, palette, "Kein Projekt ausgewählt");
            ui.label(
                RichText::new("Bitte links ein Projekt auswählen oder oben ein neues hinzufügen.")
                    .color(palette.muted),
            );
        });
        return;
    }
    if let Some(error) = app.editor_error.clone() {
        banner(ui, palette, BannerKind::Error, &error);
        ui.add_space(6.0);
        if ui.add(secondary_button("Erneut laden")).clicked() {
            app.editor = None;
            app.editor_error = None;
            app.ensure_editor();
        }
        return;
    }
    if app.editor.is_none() {
        app.ensure_editor();
    }
    let Some(editor) = app.editor.as_mut() else {
        return;
    };
    let project_dir = PathBuf::from(&editor.project_path);

    egui::ScrollArea::vertical()
        .id_salt("project_editor_scroll")
        .auto_shrink([false; 2])
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let name = if editor.config.project.name.trim().is_empty() {
                    directory_name(&project_dir)
                } else {
                    editor.config.project.name.clone()
                };
                ui.label(RichText::new(name).size(20.0).strong().color(palette.text));
                if editor.config.project.name.trim().is_empty() {
                    editor.config.project.name = directory_name(&project_dir);
                }
                if let Some(version) = &editor.version {
                    badge(
                        ui,
                        &format!("Cargo v{version}"),
                        palette.accent_soft,
                        palette.accent,
                    );
                }
                if editor.is_dirty() {
                    badge(
                        ui,
                        "Ungespeicherte Änderungen",
                        palette.warn_bg,
                        palette.warn_fg,
                    );
                }
                if !editor.exists {
                    badge(
                        ui,
                        "rustbuilder.toml fehlt",
                        palette.error_bg,
                        palette.error_fg,
                    );
                }
            });
            ui.add(
                egui::Label::new(
                    RichText::new(format!("Projektverzeichnis: {}", editor.project_path))
                        .size(12.5)
                        .color(palette.muted),
                )
                .wrap(),
            );
            if let Some(error) = &editor.metadata_error {
                ui.add_space(4.0);
                banner(ui, palette, BannerKind::Warning, error);
            }
            if let Some(error) = &editor.version_error {
                ui.add_space(4.0);
                banner(
                    ui,
                    palette,
                    BannerKind::Warning,
                    &format!("Cargo-Version: {error}"),
                );
            }
            if let Some((ok, message)) = editor.message.clone() {
                ui.add_space(4.0);
                banner(
                    ui,
                    palette,
                    if ok {
                        BannerKind::Success
                    } else {
                        BannerKind::Error
                    },
                    &message,
                );
            }
            if let Some(error) = editor.pick_error.clone() {
                ui.add_space(4.0);
                banner(ui, palette, BannerKind::Warning, &error);
            }
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                let save_text = "Konfiguration speichern";
                if ui
                    .add_enabled(
                        editor.is_dirty() || !editor.exists,
                        accent_button(palette, save_text),
                    )
                    .clicked()
                {
                    match editor.save() {
                        Ok(()) => {
                            editor.message = Some((true, "Konfiguration gespeichert.".to_owned()));
                            editor.reload_version();
                            actions.push(EditorAction::Saved);
                        }
                        Err(error) => editor.message = Some((false, error)),
                    }
                }
                if ui
                    .add_enabled(editor.is_dirty(), secondary_button("Änderungen verwerfen"))
                    .clicked()
                {
                    editor.config = editor.saved_config.clone();
                    editor.message = Some((true, "Änderungen verworfen.".to_owned()));
                }
                if ui.add(secondary_button("Metadaten neu laden")).clicked() {
                    actions.push(EditorAction::SelectProject(editor.project_path.clone()));
                }
                if ui.add(secondary_button("Projektordner öffnen")).clicked()
                    && let Err(error) = crate::ui::open_directory(&project_dir)
                {
                    editor.message = Some((false, error));
                }
            });
            ui.add_space(8.0);

            // Validierungshinweise.
            let issues = editor.validation_issues();
            if issues.is_empty() {
                banner(
                    ui,
                    palette,
                    BannerKind::Success,
                    "Konfiguration ist vollständig und gültig.",
                );
            } else {
                sub_card(ui, palette, |ui| {
                    ui.label(
                        RichText::new(format!(
                            "Konfiguration noch nicht release-bereit ({} Punkt(e)):",
                            issues.len()
                        ))
                        .strong()
                        .color(palette.warn_fg),
                    );
                    for issue in &issues {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("• {issue}")).color(palette.warn_fg),
                            )
                            .wrap(),
                        );
                    }
                });
            }
            ui.add_space(10.0);

            version_section(editor, ui, palette, &project_dir, actions);
            ui.add_space(10.0);
            project_section(editor, ui, palette);
            ui.add_space(10.0);
            build_section(editor, ui, palette, &project_dir);
            ui.add_space(10.0);
            windows_section(editor, ui, palette, &project_dir);
            ui.add_space(10.0);
            release_section(editor, ui, palette, &project_dir);
            ui.add_space(10.0);
            github_section(editor, ui, palette);
            ui.add_space(16.0);
        });
}

fn version_section(
    editor: &mut ProjectEditor,
    ui: &mut Ui,
    palette: &Palette,
    project_dir: &Path,
    actions: &mut Vec<EditorAction>,
) {
    let info = editor.version_info.clone();
    card(ui, palette, |ui| {
        ui.horizontal_wrapped(|ui| {
            section_title(ui, palette, "Projektversion");
            if let Some(info) = &info {
                badge(
                    ui,
                    info.source.label(),
                    palette.neutral_bg,
                    palette.neutral_fg,
                );
            }
        });
        ui.add_space(4.0);
        if let Some(info) = &info {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(&info.version)
                        .size(30.0)
                        .strong()
                        .color(palette.accent),
                );
                ui.add_space(8.0);
                if let Ok(parsed) = rustbuilder_core::parse_version(&info.version) {
                    ui.label(
                        RichText::new(format!(
                            "Windows-Datei-/Produktversion: {}",
                            windows_version(&parsed)
                        ))
                        .size(13.0)
                        .color(palette.muted),
                    );
                }
            });
            key_value(
                ui,
                palette,
                "Maßgebliches Manifest",
                &info.manifest_path.display().to_string(),
            );
            key_value(ui, palette, "Herkunft der Version", info.source.label());
        } else if let Some(error) = &editor.version_error {
            banner(
                ui,
                palette,
                BannerKind::Warning,
                &format!("Projektversion konnte nicht ermittelt werden: {error}"),
            );
        } else {
            ui.label(
                RichText::new("Projektversion unbekannt (Cargo-Metadaten nicht verfügbar).")
                    .color(palette.muted),
            );
        }
        ui.label(
            RichText::new(
                "Die Versionsänderung ist ein eigenständiger Vorgang: Sie schreibt ausschließlich \
                 die maßgebliche Cargo.toml (und aktualisiert bei Bedarf Cargo.lock). Sie startet \
                 weder Build noch Veröffentlichung; Build und Release verändern die Version nicht.",
            )
            .size(12.0)
            .color(palette.muted),
        );
        ui.add_space(6.0);

        let current = info.as_ref().map(|info| info.version.clone());
        let mut requested: Option<VersionChangeRequest> = None;
        field_label(ui, palette, "Automatische Erhöhung (SemVer)");
        ui.horizontal_wrapped(|ui| {
            for (label, request) in [
                ("Patch (z. B. 1.2.0 → 1.2.1)", VersionChangeRequest::Patch),
                ("Minor (z. B. 1.2.0 → 1.3.0)", VersionChangeRequest::Minor),
                ("Major (z. B. 1.2.0 → 2.0.0)", VersionChangeRequest::Major),
            ] {
                if ui
                    .add_enabled(current.is_some(), secondary_button(label))
                    .clicked()
                {
                    requested = Some(request);
                }
            }
        });
        ui.add_space(4.0);
        field_label(ui, palette, "Manuelle Version (gültige SemVer-Angabe)");
        ui.horizontal_wrapped(|ui| {
            ui.add(
                TextEdit::singleline(&mut editor.version_change.manual_version)
                    .hint_text("z. B. 1.4.0")
                    .desired_width(220.0),
            );
            if ui
                .add_enabled(
                    current.is_some(),
                    secondary_button("Manuelle Version übernehmen"),
                )
                .clicked()
            {
                requested = Some(VersionChangeRequest::Set(
                    editor.version_change.manual_version.clone(),
                ));
            }
        });

        if let Some(request) = requested {
            editor.version_change.error = None;
            editor.version_change.success = None;
            match &current {
                Some(current_text) => match rustbuilder_core::parse_version(current_text) {
                    Ok(parsed) => match request.target_version(&parsed) {
                        Ok(target) => {
                            if let Some(info) = &info {
                                editor.version_change.pending = Some(PendingVersionChange {
                                    request,
                                    current: info.version.clone(),
                                    target: target.to_string(),
                                    manifest_path: info.manifest_path.clone(),
                                    source: info.source,
                                });
                            }
                        }
                        Err(error) => {
                            editor.version_change.pending = None;
                            editor.version_change.error = Some(error.to_string());
                        }
                    },
                    Err(error) => {
                        editor.version_change.pending = None;
                        editor.version_change.error = Some(error.to_string());
                    }
                },
                None => {
                    editor.version_change.pending = None;
                    editor.version_change.error =
                        Some("Projektversion konnte nicht ermittelt werden.".to_owned());
                }
            }
        }

        if let Some(pending) = editor.version_change.pending.clone() {
            ui.add_space(8.0);
            sub_card(ui, palette, |ui| {
                ui.label(
                    RichText::new("Bestätigung der Versionsänderung")
                        .strong()
                        .color(palette.warn_fg),
                );
                ui.label(
                    RichText::new(format!(
                        "{}: {} → {}",
                        pending.request.label(),
                        pending.current,
                        pending.target
                    ))
                    .size(16.0)
                    .strong()
                    .color(palette.text),
                );
                key_value(
                    ui,
                    palette,
                    "Wird geändert",
                    &format!(
                        "{} ({})",
                        pending.manifest_path.display(),
                        pending.source.label()
                    ),
                );
                ui.label(
                    RichText::new(
                        "Eine vorhandene Cargo.lock wird bei Bedarf konsistent aktualisiert. Erst \
                         mit der Bestätigung werden Dateien verändert. Es wird kein Build und keine \
                         Veröffentlichung gestartet.",
                    )
                    .size(12.0)
                    .color(palette.muted),
                );
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(accent_button(palette, "Versionsänderung bestätigen"))
                        .clicked()
                    {
                        match change_project_version(
                            project_dir,
                            &editor.config.build.package,
                            &editor.config.project.name,
                            &pending.request,
                            true,
                        ) {
                            Ok(change) => {
                                let lock_note = if change.lockfile_updated {
                                    " · Cargo.lock aktualisiert"
                                } else {
                                    ""
                                };
                                let message = format!(
                                    "Projektversion geändert: {} → {} in '{}'{} (kein Build, keine \
                                     Veröffentlichung gestartet)",
                                    change.previous,
                                    change.new,
                                    change.manifest_path.display(),
                                    lock_note
                                );
                                editor.version_change.pending = None;
                                editor.version_change.error = None;
                                editor.version_change.success = Some(message.clone());
                                editor.reload_version();
                                actions.push(EditorAction::VersionChanged(message));
                            }
                            Err(error) => {
                                editor.version_change.error =
                                    Some(format!("Versionsänderung fehlgeschlagen: {error}"));
                            }
                        }
                    }
                    if ui.add(secondary_button("Abbrechen")).clicked() {
                        editor.version_change.pending = None;
                        editor.version_change.error = None;
                    }
                });
            });
        }
        if let Some(error) = editor.version_change.error.clone() {
            ui.add_space(6.0);
            banner(ui, palette, BannerKind::Error, &error);
        }
        if let Some(success) = editor.version_change.success.clone() {
            ui.add_space(6.0);
            banner(ui, palette, BannerKind::Success, &success);
        }
    });
}

fn project_section(editor: &mut ProjectEditor, ui: &mut Ui, palette: &Palette) {
    card(ui, palette, |ui| {
        section_title(ui, palette, "Projekt");
        ui.add_space(4.0);
        labeled_input(
            ui,
            palette,
            "project.name (Ordnername im Release-Verzeichnis und in Vorlagen)",
            &mut editor.config.project.name,
            "z. B. DiskSize",
        );
        ui.label(
            RichText::new(
                "Die führende Version wird aus der maßgeblichen Cargo.toml gelesen und nur über \
                 die eigenständige Aktion „Projektversion“ geändert.",
            )
            .size(12.0)
            .color(palette.muted),
        );
    });
}

fn build_section(editor: &mut ProjectEditor, ui: &mut Ui, palette: &Palette, project_dir: &Path) {
    card(ui, palette, |ui| {
        section_title(ui, palette, "Build");
        ui.add_space(4.0);

        let packages = editor.package_names();
        field_label(ui, palette, "build.package (Cargo-Paket)");
        ui.horizontal_wrapped(|ui| {
            ui.add(
                TextEdit::singleline(&mut editor.config.build.package)
                    .hint_text("leer bei Einzelpaket-Projekten")
                    .desired_width(240.0),
            );
            for name in &packages {
                let selected = editor.config.build.package == *name;
                if ui.selectable_label(selected, name).clicked() {
                    editor.config.build.package = name.clone();
                    if editor.config.build.targets.is_empty() {
                        let bins = editor.bin_names();
                        if !bins
                            .iter()
                            .any(|bin| bin.trim() == editor.config.build.bin.trim())
                        {
                            editor.config.build.bin = bins.first().cloned().unwrap_or_default();
                        }
                        editor
                            .config
                            .build
                            .bins
                            .retain(|bin| bins.iter().any(|name| name == bin.trim()));
                    }
                }
            }
        });
        if packages.len() > 1 {
            ui.label(
                RichText::new(format!(
                    "Workspace mit {} Paketen erkannt: {}",
                    packages.len(),
                    packages.join(", ")
                ))
                .size(12.0)
                .color(palette.muted),
            );
        } else if let Some(error) = &editor.metadata_error {
            ui.label(
                RichText::new(format!("Cargo-Metadaten nicht verfügbar: {error}"))
                    .size(12.0)
                    .color(palette.warn_fg),
            );
        }

        ui.add_space(4.0);
        let bins = editor.bin_names();
        field_label(
            ui,
            palette,
            "build.bin (einzelnes Ziel der oben gewählten Paketauswahl)",
        );
        ui.horizontal_wrapped(|ui| {
            ui.add(
                TextEdit::singleline(&mut editor.config.build.bin)
                    .hint_text("leer, wenn das Paket genau ein Binary hat")
                    .desired_width(240.0),
            );
            for name in &bins {
                let selected = editor.config.build.targets.is_empty()
                    && editor.config.build.bins.is_empty()
                    && editor.config.build.bin.trim() == name;
                if ui.selectable_label(selected, name).clicked() {
                    editor.config.build.bin = name.clone();
                    editor.config.build.bins.clear();
                    editor.config.build.targets.clear();
                }
            }
        });
        let all_targets = editor.all_build_targets();
        if !all_targets.is_empty() {
            ui.add_space(4.0);
            field_label(
                ui,
                palette,
                "Build-Ziele für Build und Release (Mehrfachauswahl, auch über Workspace-Pakete)",
            );
            let multi_package = all_targets
                .iter()
                .map(|target| target.package.as_str())
                .collect::<std::collections::HashSet<_>>()
                .len()
                > 1;
            let mut selected = editor.effective_build_targets();
            let mut changed = false;
            ui.horizontal_wrapped(|ui| {
                for target in &all_targets {
                    let label = if multi_package {
                        format!("{}: {}", target.package, target.bin)
                    } else {
                        target.bin.clone()
                    };
                    let mut checked = selected
                        .iter()
                        .any(|existing| same_build_target(existing, target));
                    if ui.checkbox(&mut checked, &label).changed() {
                        if checked {
                            selected.push(target.clone());
                        } else {
                            selected.retain(|existing| !same_build_target(existing, target));
                        }
                        changed = true;
                    }
                }
                let selected_count = all_targets
                    .iter()
                    .filter(|target| {
                        selected
                            .iter()
                            .any(|existing| same_build_target(existing, target))
                    })
                    .count();
                if selected_count != all_targets.len()
                    && ui.small_button("Alle auswählen").clicked()
                {
                    selected = all_targets.clone();
                    changed = true;
                }
                if !selected.is_empty() && ui.small_button("Keine").clicked() {
                    selected.clear();
                    changed = true;
                }
            });
            if changed {
                let ordered: Vec<BuildTarget> = all_targets
                    .iter()
                    .filter(|target| {
                        selected
                            .iter()
                            .any(|existing| same_build_target(existing, target))
                    })
                    .cloned()
                    .collect();
                apply_build_target_selection(&mut editor.config.build, &ordered);
            }
            ui.label(
                RichText::new(
                    "Alle angehakten Ziele werden nacheinander gebaut und gemeinsam ins \
                     Release-Verzeichnis übernommen (jede EXE erhält ihre eigenen \
                     Windows-Dateiinformationen). Die Auswahl gilt projektweit und wird in \
                     rustbuilder.toml gespeichert (mehrere Pakete unter build.targets, \
                     mehrere Binaries eines Pakets unter build.bins).",
                )
                .size(12.0)
                .color(palette.muted),
            );
        }

        ui.add_space(4.0);
        ui.columns(2, |columns| {
            let left = &mut columns[0];
            labeled_input(
                left,
                palette,
                "build.profile (nur release)",
                &mut editor.config.build.profile,
                "release",
            );
            let right = &mut columns[1];
            field_label(right, palette, "build.target (Windows-Ziel-Triple)");
            right.add(
                TextEdit::singleline(&mut editor.config.build.target)
                    .hint_text("leer = Host-Target")
                    .desired_width(f32::INFINITY),
            );
            right.horizontal_wrapped(|ui| {
                for target in [
                    "x86_64-pc-windows-msvc",
                    "i686-pc-windows-msvc",
                    "aarch64-pc-windows-msvc",
                ] {
                    if ui.small_button(target).clicked() {
                        editor.config.build.target = target.to_owned();
                    }
                }
            });
        });
        ui.label(
            RichText::new(format!(
                "Projektverzeichnis für Cargo: {}",
                project_dir.display()
            ))
            .size(12.0)
            .color(palette.muted),
        );
    });
}

fn same_build_target(left: &BuildTarget, right: &BuildTarget) -> bool {
    left.package == right.package && left.bin == right.bin
}

/// Überträgt die in der GUI gewählten Build-Ziele in die Konfiguration.
///
/// Ziele aus einem einzigen Paket landen wie bisher in `build.bins` bzw.
/// `build.bin`; Ziele aus mehreren Workspace-Paketen werden explizit unter
/// `build.targets` gespeichert.
fn apply_build_target_selection(
    config: &mut rustbuilder_core::BuildSection,
    selected: &[BuildTarget],
) {
    if selected.is_empty() {
        config.targets.clear();
        config.bins.clear();
        config.bin.clear();
        return;
    }
    let first_package = selected[0].package.as_str();
    let single_package = selected
        .iter()
        .all(|target| target.package == first_package);
    if single_package {
        config.package = first_package.to_owned();
        config.targets.clear();
        if selected.len() == 1 {
            config.bins.clear();
            config.bin = selected[0].bin.clone();
        } else {
            config.bin = selected[0].bin.clone();
            config.bins = selected.iter().map(|target| target.bin.clone()).collect();
        }
    } else {
        config.targets = selected.to_vec();
        config.bins.clear();
        if !selected
            .iter()
            .any(|target| target.package == config.package.trim())
        {
            config.package = first_package.to_owned();
        }
        config.bin = selected[0].bin.clone();
    }
}

fn pick_relative(project_dir: &Path, title: &str) -> std::result::Result<Option<String>, String> {
    let Some(path) = pick_file_with_title(title) else {
        return Ok(None);
    };
    let base = std::fs::canonicalize(project_dir).unwrap_or_else(|_| project_dir.to_path_buf());
    let chosen = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
    let relative = chosen.strip_prefix(&base).map_err(|_| {
        format!(
            "Die gewählte Datei muss innerhalb des Projektverzeichnisses liegen: {}",
            path.display()
        )
    })?;
    let text = relative.to_string_lossy().replace('\\', "/");
    Ok(Some(text.strip_prefix("./").unwrap_or(&text).to_owned()))
}

fn origin_badge(ui: &mut Ui, palette: &Palette, automatic: bool) {
    if automatic {
        badge(ui, "Automatisch", palette.neutral_bg, palette.neutral_fg);
    } else {
        badge(ui, "Konfigurierbar", palette.accent_soft, palette.accent);
    }
}

fn automatic_row(ui: &mut Ui, palette: &Palette, label: &str, value: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(format!("{label}:"))
                .size(13.0)
                .color(palette.muted),
        );
        ui.add(
            egui::Label::new(
                RichText::new(if value.is_empty() { "–" } else { value })
                    .size(13.0)
                    .strong()
                    .color(palette.text),
            )
            .selectable(true),
        );
        origin_badge(ui, palette, true);
    });
}

fn configurable_field(ui: &mut Ui, palette: &Palette, label: &str, value: &mut String, hint: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(label)
                .size(12.5)
                .strong()
                .color(palette.muted),
        );
        origin_badge(ui, palette, false);
    });
    ui.add(
        TextEdit::singleline(value)
            .hint_text(hint)
            .desired_width(f32::INFINITY),
    );
}

fn windows_section(editor: &mut ProjectEditor, ui: &mut Ui, palette: &Palette, project_dir: &Path) {
    let info = editor.windows_info();
    let version = editor.version.clone();
    let bin_names = editor.effective_bin_names();
    let bin_label = if bin_names.is_empty() {
        "unbekannt".to_owned()
    } else {
        bin_names.join(", ")
    };
    card(ui, palette, |ui| {
        section_title(ui, palette, "Windows-Dateiinformationen");
        ui.label(
            RichText::new(
                "Diese Werte beschreiben die erzeugte Windows-EXE (Dateieigenschaften → Details). \
                 Automatische Felder werden aus Cargo-Version und Build-Ziel abgeleitet und sind \
                 nicht direkt editierbar. Konfigurierbare Felder werden in rustbuilder.toml \
                 gespeichert; Änderungen werden mit „Konfiguration speichern“ übernommen.",
            )
            .size(12.0)
            .color(palette.muted),
        );
        ui.add_space(6.0);

        sub_card(ui, palette, |ui| {
            ui.label(
                RichText::new("Automatisch ermittelt")
                    .strong()
                    .color(palette.text),
            );
            ui.label(
                RichText::new(
                    "aus der Projektversion (Cargo-Version x.y.z → Windows x.y.z.0) und dem \
                     Build-Ziel",
                )
                .size(12.0)
                .color(palette.muted),
            );
            ui.add_space(2.0);
            let derived = info.as_ref();
            automatic_row(
                ui,
                palette,
                "Dateiversion (FileVersion)",
                derived.map(|i| i.file_version.as_str()).unwrap_or(""),
            );
            automatic_row(
                ui,
                palette,
                "Produktversion (ProductVersion)",
                derived.map(|i| i.product_version.as_str()).unwrap_or(""),
            );
            automatic_row(
                ui,
                palette,
                "Originaldateiname (OriginalFilename)",
                derived.map(|i| i.original_filename.as_str()).unwrap_or(""),
            );
            automatic_row(
                ui,
                palette,
                "Interner Name (InternalName)",
                derived.map(|i| i.internal_name.as_str()).unwrap_or(""),
            );
            ui.label(
                RichText::new(format!(
                    "Grundlage: Projektversion {} – Build-Ziel(e) {}",
                    version.as_deref().unwrap_or("unbekannt"),
                    bin_label
                ))
                .size(11.5)
                .color(palette.muted),
            );
        });
        ui.add_space(6.0);

        sub_card(ui, palette, |ui| {
            ui.label(
                RichText::new("Konfigurierbar (in rustbuilder.toml)")
                    .strong()
                    .color(palette.text),
            );
            ui.add_space(2.0);
            ui.columns(2, |columns| {
                let left = &mut columns[0];
                configurable_field(
                    left,
                    palette,
                    "Produktname · windows.product_name (ProductName)",
                    &mut editor.config.windows.product_name,
                    "z. B. DiskSize",
                );
                configurable_field(
                    left,
                    palette,
                    "Dateibeschreibung · windows.file_description (FileDescription)",
                    &mut editor.config.windows.file_description,
                    "Kurzbeschreibung der Anwendung",
                );
                let right = &mut columns[1];
                configurable_field(
                    right,
                    palette,
                    "Hersteller · windows.company_name (CompanyName)",
                    &mut editor.config.windows.company_name,
                    "z. B. Eigener Hersteller",
                );
                configurable_field(
                    right,
                    palette,
                    "Copyright · windows.copyright (LegalCopyright)",
                    &mut editor.config.windows.copyright,
                    "z. B. Copyright 2026",
                );
            });
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Programmsymbol · windows.icon (ICO-Pfad, relativ zum Projekt)")
                        .size(12.5)
                        .strong()
                        .color(palette.muted),
                );
                origin_badge(ui, palette, false);
            });
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 130.0).max(160.0);
                ui.add(
                    TextEdit::singleline(&mut editor.config.windows.icon)
                        .hint_text("z. B. assets/app.ico")
                        .desired_width(width),
                );
                if ui.add(secondary_button("Datei wählen…")).clicked() {
                    match pick_relative(project_dir, "Icon auswählen (ICO)") {
                        Ok(Some(path)) => {
                            editor.config.windows.icon = path;
                            editor.pick_error = None;
                        }
                        Ok(None) => {}
                        Err(error) => editor.pick_error = Some(error),
                    }
                }
            });
            match inspect_icon(project_dir, &editor.config.windows.icon) {
                IconInfo::Valid {
                    configured, path, ..
                } => {
                    ui.label(
                        RichText::new(format!(
                            "Icon gefunden und gültig: {configured} ({})",
                            path.display()
                        ))
                        .size(12.0)
                        .color(palette.success_fg),
                    );
                }
                IconInfo::Invalid { reason, .. } => {
                    ui.label(
                        RichText::new(format!(
                            "{reason} (Hinweis – Build und Release bleiben ohne Icon möglich)"
                        ))
                        .size(12.0)
                        .color(palette.warn_fg),
                    );
                }
                IconInfo::NotConfigured => {
                    ui.label(
                        RichText::new(
                            "Kein Icon konfiguriert (optional – es wird keine ICON-Ressource \
                             eingebettet).",
                        )
                        .size(12.0)
                        .color(palette.muted),
                    );
                }
            }
        });
        ui.add_space(6.0);

        let hints = editor.config.windows_hints(project_dir);
        if hints.is_empty() {
            ui.label(
                RichText::new("Alle optionalen Windows-Angaben sind vollständig.")
                    .size(12.5)
                    .color(palette.success_fg),
            );
        } else {
            sub_card(ui, palette, |ui| {
                ui.label(
                    RichText::new(format!(
                        "Hinweise zu optionalen Angaben ({}) – nicht blockierend für Build und \
                         Release:",
                        hints.len()
                    ))
                    .strong()
                    .color(palette.warn_fg),
                );
                for hint in &hints {
                    ui.add(
                        egui::Label::new(RichText::new(format!("• {hint}")).color(palette.warn_fg))
                            .wrap(),
                    );
                }
            });
        }
    });
}

fn release_section(editor: &mut ProjectEditor, ui: &mut Ui, palette: &Palette, project_dir: &Path) {
    card(ui, palette, |ui| {
        section_title(ui, palette, "Release-Dateien");
        ui.add_space(4.0);
        ui.checkbox(
            &mut editor.config.release.zip,
            "ZIP-Archiv erstellen und als Asset veröffentlichen (release.zip)",
        );
        if !editor.config.release.zip {
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "ZIP ist deaktiviert: Es wird kein ZIP-Archiv erstellt. Dateien mit Modus \
                         \"Nur im ZIP\" werden ignoriert; \"Einzeln + ZIP\" wirkt wie \"Einzeln \
                         hochladen\" (nur einzeln).",
                    )
                    .size(12.0)
                    .color(palette.muted),
                )
                .wrap(),
            );
        }
        ui.add_space(4.0);
        ui.columns(2, |columns| {
            let left = &mut columns[0];
            labeled_input(
                left,
                palette,
                "release.zip_name",
                &mut editor.config.release.zip_name,
                "{project}-{version}-{target}.zip",
            );
            let right = &mut columns[1];
            field_label(right, palette, "release.exe_mode (EXE veröffentlichen)");
            file_mode_combo(right, "exe_mode", &mut editor.config.release.exe_mode);
        });
        if editor.config.release.zip
            && let Some(version) = &editor.version
        {
            let name = editor.config.render_zip_name(
                &editor.config.project.name,
                version,
                &editor.config.build.target,
            );
            ui.label(
                RichText::new(format!("Vorschau ZIP-Name: {name}"))
                    .size(12.0)
                    .color(palette.muted),
            );
        }
        ui.label(
            RichText::new(
                "Platzhalter: {project}, {version}, {target}, {architecture}. Die SHA256SUMS.txt \
                 wird immer erzeugt und veröffentlicht.",
            )
            .size(12.0)
            .color(palette.muted),
        );
        ui.add_space(8.0);
        ui.label(
            RichText::new("Weitere Dateien ([[release.files]])")
                .strong()
                .color(palette.text),
        );
        ui.label(
            RichText::new(
                "Modi: „Nicht veröffentlichen“ (weder Upload noch ZIP), „Einzeln hochladen“, \
                 „Nur im ZIP“, „Einzeln + ZIP“.",
            )
            .size(12.0)
            .color(palette.muted),
        );
        ui.add_space(4.0);

        let mut remove_index = None;
        let mut picked: Option<(usize, std::result::Result<Option<String>, String>)> = None;
        egui::Grid::new("release_files_grid")
            .num_columns(5)
            .spacing([6.0, 6.0])
            .striped(true)
            .show(ui, |ui| {
                ui.label(
                    RichText::new("Quelle (relativ)")
                        .size(12.0)
                        .color(palette.muted),
                );
                ui.label(RichText::new("Zielname").size(12.0).color(palette.muted));
                ui.label(RichText::new("Modus").size(12.0).color(palette.muted));
                ui.label("");
                ui.label("");
                ui.end_row();
                for (index, file) in editor.config.release.files.iter_mut().enumerate() {
                    ui.add(
                        TextEdit::singleline(&mut file.source)
                            .hint_text("z. B. README.md")
                            .desired_width(170.0),
                    );
                    ui.add(
                        TextEdit::singleline(&mut file.destination)
                            .hint_text("leer = wie Quelle")
                            .desired_width(150.0),
                    );
                    file_mode_combo(ui, ("file_mode", index), &mut file.mode);
                    if ui.small_button("Quelle wählen…").clicked() {
                        picked =
                            Some((index, pick_relative(project_dir, "Release-Datei auswählen")));
                    }
                    if ui.small_button("Entfernen").clicked() {
                        remove_index = Some(index);
                    }
                    ui.end_row();
                }
            });
        if let Some((index, result)) = picked {
            match result {
                Ok(Some(path)) => {
                    if let Some(file) = editor.config.release.files.get_mut(index) {
                        if file.destination.trim().is_empty() {
                            file.destination = path.rsplit('/').next().unwrap_or(&path).to_owned();
                        }
                        file.source = path;
                        editor.pick_error = None;
                    }
                }
                Ok(None) => {}
                Err(error) => editor.pick_error = Some(error),
            }
        }
        if let Some(index) = remove_index
            && index < editor.config.release.files.len()
        {
            editor.config.release.files.remove(index);
        }
        if editor.config.release.files.is_empty() {
            ui.label(
                RichText::new("Keine weiteren Dateien konfiguriert.")
                    .size(12.5)
                    .color(palette.muted),
            );
        }
        ui.add_space(4.0);
        if ui.add(secondary_button("Datei hinzufügen")).clicked() {
            editor.config.release.files.push(ReleaseFile {
                source: String::new(),
                destination: String::new(),
                mode: FileMode::Both,
            });
        }
        ui.label(
            RichText::new(
                "Leerer Zielname übernimmt den Dateinamen der Quelle. Änderungen an \
                Dateien außerhalb des Release-Verzeichnisses nimmt RustBuilder nicht vor.",
            )
            .size(12.0)
            .color(palette.muted),
        );
    });
}

fn github_section(editor: &mut ProjectEditor, ui: &mut Ui, palette: &Palette) {
    card(ui, palette, |ui| {
        section_title(ui, palette, "GitHub-Release");
        ui.add_space(4.0);
        ui.checkbox(
            &mut editor.config.github.enabled,
            "GitHub-Veröffentlichung für dieses Projekt aktivieren (github.enabled)",
        );
        ui.add_space(4.0);
        ui.columns(2, |columns| {
            let left = &mut columns[0];
            labeled_input(
                left,
                palette,
                "github.repository",
                &mut editor.config.github.repository,
                "owner/repo",
            );
            labeled_input(
                left,
                palette,
                "github.tag_name",
                &mut editor.config.github.tag_name,
                "v{version}",
            );
            labeled_input(
                left,
                palette,
                "github.target_commitish",
                &mut editor.config.github.target_commitish,
                "leer = Standard-Branch von GitHub",
            );
            let right = &mut columns[1];
            labeled_input(
                right,
                palette,
                "github.name",
                &mut editor.config.github.name,
                "{project} v{version}",
            );
            right.add_space(22.0);
            right.checkbox(
                &mut editor.config.github.draft,
                "Entwurf (draft) – nicht sofort öffentlich",
            );
            right.checkbox(
                &mut editor.config.github.prerelease,
                "Vorabversion (prerelease)",
            );
            right.checkbox(
                &mut editor.config.github.make_latest,
                "Als neuestes Release markieren (make_latest)",
            );
        });
        ui.add_space(4.0);
        labeled_multiline(
            ui,
            palette,
            "github.body (voreingestellter Release-Text, optional)",
            &mut editor.config.github.body,
            3,
            "Kann bei der Veröffentlichung bearbeitet oder aus Datei/CHANGELOG geladen werden.",
        );
        if let Some(version) = &editor.version {
            let project = &editor.config.project.name;
            let target = &editor.config.build.target;
            ui.label(
                RichText::new(format!(
                    "Vorschau: Tag '{}' · Name '{}'",
                    editor.config.render_tag_name(project, version, target),
                    editor.config.render_release_name(project, version, target)
                ))
                .size(12.0)
                .color(palette.muted),
            );
        }
        ui.label(
            RichText::new(
                "Zugangsdaten (GitHub-Token) gehören niemals in diese Datei. Sie werden unter \
                 „Einstellungen“ sicher verwaltet.",
            )
            .size(12.0)
            .color(palette.warn_fg),
        );
    });
}

fn file_mode_combo(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    mode: &mut FileMode,
) {
    egui::ComboBox::from_id_salt(id_salt)
        .selected_text(mode.label())
        .width(170.0)
        .show_ui(ui, |ui| {
            for option in FileMode::ALL {
                ui.selectable_value(mode, option, option.label());
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustbuilder_core::BuildSection;

    #[test]
    fn cross_package_selection_is_stored_in_build_targets() {
        let mut build = BuildSection {
            package: "archive".to_owned(),
            bin: "archive".to_owned(),
            ..Default::default()
        };
        let selected = vec![
            BuildTarget {
                package: "archive".to_owned(),
                bin: "archive".to_owned(),
            },
            BuildTarget {
                package: "archive-cli".to_owned(),
                bin: "archive-cli".to_owned(),
            },
        ];
        apply_build_target_selection(&mut build, &selected);
        assert_eq!(build.targets, selected);
        assert!(build.bins.is_empty());
        assert_eq!(build.package, "archive");
        assert_eq!(build.bin, "archive");

        // Einzelnes Paket mit mehreren Binaries bleibt bei build.bins.
        let mut build = BuildSection {
            package: "DiskSize".to_owned(),
            ..Default::default()
        };
        let selected = vec![
            BuildTarget {
                package: "DiskSize".to_owned(),
                bin: "DiskSize".to_owned(),
            },
            BuildTarget {
                package: "DiskSize".to_owned(),
                bin: "disksize-cli".to_owned(),
            },
        ];
        apply_build_target_selection(&mut build, &selected);
        assert_eq!(build.bins, vec!["DiskSize", "disksize-cli"]);
        assert_eq!(build.package, "DiskSize");
        assert_eq!(build.bin, "DiskSize");
        assert!(build.targets.is_empty());

        // Auswahl leeren entfernt alle Angaben.
        apply_build_target_selection(&mut build, &[]);
        assert!(build.targets.is_empty());
        assert!(build.bins.is_empty());
        assert!(build.bin.is_empty());
    }
}
