//! Übersichtsseite mit automatischer Projektprüfung und Statusangaben.

use crate::app::{Page, RustBuilderApp};
use crate::ui::theme::{self, Palette};
use crate::ui::{
    BannerKind, accent_button, banner, card, key_value, page_header, secondary_button,
    section_title, status_badges,
};
use eframe::egui::{self, RichText, Ui};

pub fn show(app: &mut RustBuilderApp, ui: &mut Ui) {
    let palette = theme::palette(ui);
    page_header(
        ui,
        &palette,
        "Übersicht",
        "Automatische Projektprüfung: Versionen, Git-Status, Konfiguration, Build-Artefakte und GitHub-Releases.",
    );

    if let Some(notice) = app.startup_notice.clone() {
        banner(ui, &palette, BannerKind::Warning, &notice);
        ui.add_space(6.0);
    }

    let checking = app.status_job.is_some();
    ui.horizontal_wrapped(|ui| {
        if checking {
            ui.spinner();
            let (completed, total) = app
                .status_job
                .as_ref()
                .map(|job| (job.completed.min(job.total), job.total))
                .unwrap_or((0, 0));
            ui.label(
                RichText::new(format!("Projektprüfung läuft … ({completed}/{total})"))
                    .color(palette.accent),
            );
        } else {
            ui.label(RichText::new("Projektprüfung abgeschlossen").color(palette.muted));
        }
        if ui
            .add_enabled(
                !checking && !app.settings.projects.is_empty(),
                secondary_button("Jetzt prüfen"),
            )
            .clicked()
        {
            app.start_status_check();
        }
        if ui
            .add_enabled(
                !app.settings.projects.is_empty(),
                accent_button(&palette, "Alle Projekte erneut prüfen"),
            )
            .clicked()
        {
            app.start_status_check();
        }
        ui.label(
            RichText::new("Die Prüfung ist rein lesend und ändert keine Dateien oder Repositorys.")
                .size(12.0)
                .color(palette.muted),
        );
    });
    ui.add_space(10.0);

    if app.settings.projects.is_empty() {
        card(ui, &palette, |ui| {
            section_title(ui, &palette, "Noch keine Projekte registriert");
            ui.label(
                RichText::new(
                    "Fügen Sie auf der Seite „Projekte“ ein Cargo-Projektverzeichnis hinzu. \
                     RustBuilder liest die Version aus der Cargo.toml und legt bei Bedarf eine \
                     rustbuilder.toml an.",
                )
                .color(palette.text),
            );
            ui.add_space(8.0);
            if ui
                .add(accent_button(&palette, "Zu den Projekten"))
                .clicked()
            {
                app.navigate(Page::Projects);
            }
        });
        return;
    }

    let projects = app.settings.projects.clone();
    egui::ScrollArea::vertical()
        .auto_shrink([false; 2])
        .show(ui, |ui| {
            for project_path in &projects {
                project_card(app, ui, &palette, project_path);
                ui.add_space(10.0);
            }
        });
}

fn project_card(app: &mut RustBuilderApp, ui: &mut Ui, palette: &Palette, project_path: &str) {
    let status = app.status_for(project_path).cloned();
    let fallback_name = std::path::Path::new(project_path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(project_path)
        .to_owned();
    let name = status
        .as_ref()
        .map(|status| status.project_name.clone())
        .unwrap_or(fallback_name);

    card(ui, palette, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&name).size(18.0).strong().color(palette.text));
            if let Some(status) = &status {
                if let Some(version) = &status.cargo_version {
                    crate::ui::badge(
                        ui,
                        &format!("v{version}"),
                        palette.accent_soft,
                        palette.accent,
                    );
                }
                status_badges(ui, palette, &status.flags);
            } else if app.status_job.is_some() {
                ui.spinner();
                ui.label(RichText::new("wird geprüft …").color(palette.muted));
            } else {
                ui.label(RichText::new("noch nicht geprüft").color(palette.muted));
            }
        });
        key_value(ui, palette, "Pfad", project_path);
        ui.add_space(6.0);

        if let Some(status) = &status {
            if let Some(error) = &status.github_error {
                banner(ui, palette, BannerKind::Warning, error);
                ui.add_space(4.0);
            }

            ui.columns(2, |columns| {
                let left = &mut columns[0];
                key_value(
                    left,
                    palette,
                    "Cargo-Version",
                    status.cargo_version.as_deref().unwrap_or("unbekannt"),
                );
                key_value(
                    left,
                    palette,
                    "Windows-Version",
                    status.windows_version.as_deref().unwrap_or("–"),
                );
                key_value(
                    left,
                    palette,
                    "GitHub-Version",
                    status
                        .latest_github_version
                        .as_deref()
                        .unwrap_or("keine veröffentlichte Version"),
                );
                key_value(
                    left,
                    palette,
                    "Release-Tag",
                    &match (&status.release_tag, status.release_tag_exists) {
                        (Some(tag), true) => format!("{tag} (existiert auf GitHub)"),
                        (Some(tag), false) => format!("{tag} (noch nicht veröffentlicht)"),
                        (None, _) => "–".to_owned(),
                    },
                );

                let right = &mut columns[1];
                let git = &status.git;
                if git.available {
                    let branch = git.branch.as_deref().unwrap_or("unbekannt");
                    let commit = git.last_commit.as_deref().unwrap_or("unbekannt");
                    key_value(
                        right,
                        palette,
                        "Git",
                        &format!(
                            "{branch} @ {commit}{}",
                            if git.dirty {
                                " (nicht eingecheckte Änderungen)"
                            } else {
                                ""
                            }
                        ),
                    );
                } else {
                    key_value(right, palette, "Git", "keine Git-Informationen verfügbar");
                }
                key_value(
                    right,
                    palette,
                    "Zuletzt geprüft",
                    if status.checked_at.is_empty() {
                        "–"
                    } else {
                        &status.checked_at
                    },
                );
                key_value(
                    right,
                    palette,
                    "GitHub-Assets",
                    if status.github_assets.is_empty() {
                        "keine".to_owned()
                    } else {
                        status.github_assets.join(", ")
                    }
                    .as_str(),
                );
                if !status.missing_assets.is_empty() {
                    key_value(
                        right,
                        palette,
                        "Fehlende Assets",
                        &status.missing_assets.join(", "),
                    );
                }
            });

            if !status.config_issues.is_empty() {
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Konfigurationsprobleme")
                        .strong()
                        .color(palette.error_fg),
                );
                for issue in &status.config_issues {
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("• {issue}")).color(palette.error_fg),
                        )
                        .wrap(),
                    );
                }
            }

            if !status.config_hints.is_empty() {
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Hinweise (nicht blockierend)")
                        .strong()
                        .color(palette.warn_fg),
                );
                for hint in &status.config_hints {
                    ui.add(
                        egui::Label::new(RichText::new(format!("• {hint}")).color(palette.warn_fg))
                            .wrap(),
                    );
                }
            }

            if !status.local_artifacts.is_empty() {
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Lokale Build-Artefakte")
                        .strong()
                        .color(palette.text),
                );
                for artifact in &status.local_artifacts {
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("• {artifact}")).color(palette.muted),
                        )
                        .wrap(),
                    );
                }
            }

            ui.add_space(4.0);
            if !status.github_assets.is_empty() {
                ui.collapsing("GitHub-Release-Assets", |ui| {
                    for asset in &status.github_assets {
                        ui.label(RichText::new(format!("• {asset}")).color(palette.text));
                    }
                });
            }
        }

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add(accent_button(palette, "Release-Build starten"))
                .clicked()
            {
                app.select_project(project_path);
                app.navigate(Page::Build);
            }
            if ui.add(secondary_button("Veröffentlichen")).clicked() {
                app.select_project(project_path);
                app.navigate(Page::Publish);
            }
            if ui.add(secondary_button("Details anzeigen")).clicked() {
                app.select_project(project_path);
                app.navigate(Page::Projects);
            }
            if ui.add(secondary_button("Pfad öffnen")).clicked()
                && let Err(error) = crate::ui::open_directory(std::path::Path::new(project_path))
            {
                app.log_warn(&error);
            }
        });
    });
}
