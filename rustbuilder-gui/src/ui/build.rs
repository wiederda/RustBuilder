//! Seite „Build“: Release-Build starten, Fortschritt verfolgen, abbrechen und
//! das erzeugte Release (Dateien, ZIP, Prüfsummen) anzeigen.

use crate::app::{Page, RustBuilderApp};
use crate::ui::theme::{self, Palette};
use crate::ui::{
    BannerKind, accent_button, badge, banner, card, code_block, danger_button, format_size,
    key_value, page_header, secondary_button, section_title, sub_card,
};
use eframe::egui::{self, RichText, Ui};
use rustbuilder_core::ReleaseResult;

pub fn show(app: &mut RustBuilderApp, ui: &mut Ui) {
    let palette = theme::palette(ui);
    page_header(
        ui,
        &palette,
        "Build",
        "Release-Build mit eingebetteten Windows-Ressourcen, Release-Verzeichnis, ZIP-Archiv und SHA-256-Prüfsummen.",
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

    let status = app.status_for(&project_path).cloned();
    let project_name = status
        .as_ref()
        .map(|status| status.project_name.clone())
        .unwrap_or_else(|| {
            std::path::Path::new(&project_path)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("Projekt")
                .to_owned()
        });
    let release_root = app.settings.release_root.clone();
    let build_running = app.build_job.is_some();
    let other_job_running = app.publish_job.is_some() || app.status_job.is_some();
    let progress = app.build_job.as_ref().map(|job| {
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
    let last_release = app
        .last_release
        .as_ref()
        .filter(|(path, _)| *path == project_path)
        .map(|(_, result)| result.clone());

    let mut start_build = false;
    let mut cancel_build = false;
    let mut go_projects = false;
    let mut go_publish = false;
    let mut open_dir: Option<std::path::PathBuf> = None;

    egui::ScrollArea::vertical()
        .id_salt("build_scroll")
        .auto_shrink([false; 2])
        .show(ui, |ui| {
            // Projekt und Konfigurationsstatus.
            card(ui, &palette, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(&project_name)
                            .size(19.0)
                            .strong()
                            .color(palette.text),
                    );
                    if let Some(status) = &status {
                        if let Some(version) = &status.cargo_version {
                            badge(
                                ui,
                                &format!("Cargo v{version}"),
                                palette.accent_soft,
                                palette.accent,
                            );
                        }
                        if let Some(windows) = &status.windows_version {
                            badge(
                                ui,
                                &format!("Windows {windows}"),
                                palette.neutral_bg,
                                palette.neutral_fg,
                            );
                        }
                        if status.has_config {
                            badge(
                                ui,
                                "Konfiguration vorhanden",
                                palette.success_bg,
                                palette.success_fg,
                            );
                        }
                    }
                });
                key_value(ui, &palette, "Projektverzeichnis", &project_path);
                key_value(
                    ui,
                    &palette,
                    "Release-Wurzelverzeichnis",
                    if release_root.trim().is_empty() {
                        "(nicht konfiguriert – siehe Einstellungen)"
                    } else {
                        release_root.trim()
                    },
                );
                if let Some(status) = &status {
                    if !status.config_issues.is_empty() {
                        ui.add_space(6.0);
                        sub_card(ui, &palette, |ui| {
                            ui.label(
                                RichText::new(
                                    "Die Konfiguration muss vor dem Release-Build vollständig sein:",
                                )
                                .strong()
                                .color(palette.error_fg),
                            );
                            for issue in &status.config_issues {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!("• {issue}"))
                                            .size(12.5)
                                            .color(palette.error_fg),
                                    )
                                    .wrap(),
                                );
                            }
                            ui.add_space(4.0);
                            if ui.add(secondary_button("Konfiguration bearbeiten")).clicked() {
                                go_projects = true;
                            }
                        });
                    }
                    if !status.config_hints.is_empty() {
                        ui.add_space(6.0);
                        sub_card(ui, &palette, |ui| {
                            ui.label(
                                RichText::new(
                                    "Hinweise zu optionalen Metadaten (nicht blockierend – Build \
                                     und Release bleiben möglich):",
                                )
                                .strong()
                                .color(palette.warn_fg),
                            );
                            for hint in &status.config_hints {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!("• {hint}"))
                                            .size(12.5)
                                            .color(palette.warn_fg),
                                    )
                                    .wrap(),
                                );
                            }
                        });
                    }
                    if !status.local_artifacts.is_empty() {
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new("Vorhandene lokale Build-Artefakte")
                                .strong()
                                .color(palette.text),
                        );
                        for artifact in &status.local_artifacts {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("• {artifact}"))
                                        .size(12.5)
                                        .color(palette.muted),
                                )
                                .wrap(),
                            );
                        }
                    }
                }
                if !release_root.trim().is_empty()
                    && let Some(version) = status
                        .as_ref()
                        .and_then(|status| status.cargo_version.as_deref())
                        && let Ok(directory) = rustbuilder_core::release_dir(
                            std::path::Path::new(release_root.trim()),
                            &project_name,
                            version,
                        ) {
                            key_value(
                                ui,
                                &palette,
                                "Geplantes Release-Verzeichnis",
                                &format!("{} ({})", directory.display(), state_label(&directory)),
                            );
                        }
            });
            ui.add_space(10.0);

            // Build-Optionen und Steuerung.
            card(ui, &palette, |ui| {
                section_title(ui, &palette, "Release-Build");
                ui.label(
                    RichText::new(
                        "Ablauf: Konfiguration lesen → Cargo-Version → validieren → \
                         Windows-Ressourcen (Version, Produktname, Beschreibung, Firma, \
                         Copyright, Icon) → Cargo-Release-Build → Dateien übernehmen → \
                         ZIP-Archiv → SHA-256-Prüfsummen → Release-Übersicht.",
                    )
                    .size(12.5)
                    .color(palette.muted),
                );
                ui.label(
                    RichText::new(
                        "RustBuilder ändert weder die Cargo.toml noch die Version. Git-Commits, \
                         Tags oder Pushes werden nicht ausgeführt.",
                    )
                    .size(12.5)
                    .color(palette.muted),
                );
                ui.add_space(6.0);
                ui.checkbox(
                    &mut app.build_overwrite,
                    "Bestehendes, nicht leeres Release-Verzeichnis überschreiben (vorher bestätigen)",
                );
                if app.build_overwrite {
                    ui.add_space(4.0);
                    banner(
                        ui,
                        &palette,
                        BannerKind::Warning,
                        "Achtung: Ein bestehendes Release-Verzeichnis wird beim Build gelöscht und \
                         neu erstellt. Ohne diese Option bricht der Build ab, wenn das Verzeichnis \
                         bereits Dateien enthält.",
                    );
                }
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    let enabled = !build_running && !other_job_running;
                    if ui
                        .add_enabled(enabled, accent_button(&palette, "Release-Build starten"))
                        .clicked()
                    {
                        start_build = true;
                    }
                    if build_running {
                        if ui
                            .add(danger_button(&palette, "Build abbrechen"))
                            .clicked()
                        {
                            cancel_build = true;
                        }
                        ui.spinner();
                        ui.label(
                            RichText::new("Release-Build läuft …").color(palette.accent),
                        );
                    } else if other_job_running {
                        ui.label(
                            RichText::new(
                                "Andere Hintergrundaufgabe läuft – bitte warten oder abbrechen.",
                            )
                            .size(12.5)
                            .color(palette.muted),
                        );
                    }
                });

                if let Some((ok, message)) = app.build_message.clone() {
                    ui.add_space(6.0);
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
                }

                if let Some((percent, stage, lines)) = &progress {
                    ui.add_space(10.0);
                    ui.add(
                        egui::ProgressBar::new(f32::from(*percent) / 100.0)
                            .show_percentage()
                            .text(stage.clone()),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Build-Ausgabe")
                            .size(12.5)
                            .strong()
                            .color(palette.text),
                    );
                    egui::ScrollArea::vertical()
                        .id_salt("build_output_scroll")
                        .max_height(220.0)
                        .auto_shrink([false, true])
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            code_block(ui, &palette, &lines.join("\n"));
                        });
                }
            });
            ui.add_space(10.0);

            // Release-Übersicht.
            if let Some(result) = &last_release {
                release_overview(ui, &palette, result, &mut go_publish, &mut open_dir);
            } else {
                card(ui, &palette, |ui| {
                    ui.label(
                        RichText::new(
                            "Noch kein Release-Build in dieser Sitzung erstellt. Nach erfolgreichem \
                             Build erscheint hier die Release-Übersicht mit allen Dateien, \
                             Prüfsummen und Upload-Namen.",
                        )
                        .color(palette.muted),
                    );
                });
            }
        });

    if start_build {
        app.start_build();
    }
    if cancel_build {
        app.cancel_build();
    }
    if go_projects {
        app.ensure_editor();
        app.navigate(Page::Projects);
    }
    if go_publish {
        app.navigate(Page::Publish);
    }
    if let Some(directory) = open_dir
        && let Err(error) = crate::ui::open_directory(&directory)
    {
        app.log_warn(&error);
        app.build_message = Some((false, error));
    }
}

fn state_label(directory: &std::path::Path) -> &'static str {
    if !directory.exists() {
        return "wird neu erstellt";
    }
    let has_entries = std::fs::read_dir(directory)
        .map(|mut entries| entries.next().is_some())
        .unwrap_or(false);
    if has_entries {
        "existiert und enthält bereits Dateien"
    } else {
        "existiert und ist leer"
    }
}

fn release_overview(
    ui: &mut Ui,
    palette: &Palette,
    result: &ReleaseResult,
    go_publish: &mut bool,
    open_dir: &mut Option<std::path::PathBuf>,
) {
    card(ui, palette, |ui| {
        ui.horizontal_wrapped(|ui| {
            section_title(ui, palette, "Release-Übersicht");
            badge(
                ui,
                &format!("{} v{}", result.project, result.version),
                palette.success_bg,
                palette.success_fg,
            );
            badge(
                ui,
                &format!("Windows {}", result.windows_version),
                palette.neutral_bg,
                palette.neutral_fg,
            );
            badge(ui, &result.target, palette.neutral_bg, palette.neutral_fg);
        });
        ui.add_space(4.0);
        key_value(
            ui,
            palette,
            "Release-Verzeichnis",
            &result.release_dir.display().to_string(),
        );
        key_value(
            ui,
            palette,
            "ZIP-Archiv",
            &result
                .zip_path
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "nicht aktiviert".to_owned()),
        );
        key_value(
            ui,
            palette,
            "Prüfsummen",
            &result.checksums_path.display().to_string(),
        );
        key_value(
            ui,
            palette,
            "Erstellt",
            &format!("{} bis {}", result.started_at, result.finished_at),
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add(accent_button(palette, "Zur Veröffentlichung"))
                .clicked()
            {
                *go_publish = true;
            }
            if ui.add(secondary_button("Release-Ordner öffnen")).clicked() {
                *open_dir = Some(result.release_dir.clone());
            }
        });
        ui.add_space(8.0);

        ui.label(
            RichText::new(format!("Dateien im Release ({})", result.files.len()))
                .strong()
                .color(palette.text),
        );
        egui::Grid::new("release_overview_grid")
            .num_columns(6)
            .striped(true)
            .spacing([12.0, 5.0])
            .show(ui, |ui| {
                for heading in [
                    "Datei / Upload-Name",
                    "Herkunft",
                    "Größe",
                    "SHA-256",
                    "Im ZIP",
                    "Einzeln",
                ] {
                    ui.label(RichText::new(heading).size(12.0).color(palette.muted));
                }
                ui.end_row();
                for file in &result.files {
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                file.upload_name
                                    .clone()
                                    .unwrap_or_else(|| file.relative_path.clone()),
                            )
                            .monospace()
                            .size(12.5)
                            .color(palette.text),
                        )
                        .wrap(),
                    )
                    .on_hover_text(format!("Relativer Pfad: {}", file.relative_path));
                    ui.label(
                        RichText::new(file.origin_label())
                            .size(12.5)
                            .color(palette.muted),
                    );
                    ui.label(
                        RichText::new(format_size(file.size))
                            .size(12.5)
                            .color(palette.text),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(short_hash(&file.sha256))
                                .monospace()
                                .size(12.5)
                                .color(palette.text),
                        )
                        .wrap(),
                    )
                    .on_hover_text(&file.sha256);
                    ui.label(if file.in_zip { "Ja" } else { "Nein" });
                    ui.label(if file.upload_name.is_some() {
                        "Ja"
                    } else {
                        "Nein"
                    });
                    ui.end_row();
                }
            });
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Bewegen Sie den Mauszeiger über eine Prüfsumme, um den vollständigen SHA-256-Wert \
                 anzuzeigen. Die Datei SHA256SUMS.txt enthält alle Prüfsummen.",
            )
            .size(12.0)
            .color(palette.muted),
        );
    });
}

fn short_hash(hash: &str) -> String {
    if hash.len() > 16 && hash.is_char_boundary(16) {
        format!("{}…", &hash[..16])
    } else {
        hash.to_owned()
    }
}
