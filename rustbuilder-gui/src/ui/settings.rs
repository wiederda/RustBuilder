//! Seite „Einstellungen“: globale Einstellungen, Theme und sichere
//! Verwaltung des GitHub-Tokens.

use crate::app::RustBuilderApp;
use crate::ui::theme;
use crate::ui::{
    BannerKind, accent_button, badge, banner, card, danger_button, field_label, key_value,
    labeled_input, page_header, secondary_button, section_title,
};
use eframe::egui::{self, RichText, TextEdit, Ui};
use rust_core_gui::file_select::pick_folder_with_title;
use rustbuilder_core::config::{
    self, CREDENTIAL_SERVICE, DEFAULT_GITHUB_TOKEN_ENV, GITHUB_TOKEN_ACCOUNT,
};
use rustbuilder_core::{
    ThemeMode, delete_github_token, log_dir, settings_path, store_github_token,
};

pub fn show(app: &mut RustBuilderApp, ui: &mut Ui) {
    let palette = theme::palette(ui);
    page_header(
        ui,
        &palette,
        "Einstellungen",
        "Globale RustBuilder-Einstellungen und sichere GitHub-Token-Verwaltung.",
    );

    let mut save_settings = false;
    let mut pick_release_root = false;
    let mut open_release_root = false;
    let mut open_config_dir = false;
    let mut store_token = false;
    let mut delete_token = false;
    let mut open_log_dir = false;

    if let Some((ok, message)) = app.settings_message.clone() {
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

    egui::ScrollArea::vertical()
        .id_salt("settings_scroll")
        .auto_shrink([false; 2])
        .show(ui, |ui| {
            // Allgemeine Einstellungen.
            card(ui, &palette, |ui| {
                section_title(ui, &palette, "Allgemein");
                ui.add_space(4.0);
                field_label(
                    ui,
                    &palette,
                    "Release-Wurzelverzeichnis (release_root) – Releases werden unter <release_root>\\<Projekt>\\<Version> abgelegt",
                );
                ui.horizontal(|ui| {
                    let width = (ui.available_width() - 250.0).max(180.0);
                    ui.add(
                        TextEdit::singleline(&mut app.settings.release_root)
                            .hint_text(r"D:\RustBuild")
                            .desired_width(width),
                    );
                    if ui.add(secondary_button("Ordner wählen…")).clicked() {
                        pick_release_root = true;
                    }
                    if ui.add(secondary_button("Öffnen")).clicked() {
                        open_release_root = true;
                    }
                });
                ui.add_space(8.0);

                field_label(ui, &palette, "Design (hell/dunkel)");
                ui.horizontal(|ui| {
                    for mode in [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark] {
                        let selected = app.settings.theme == mode;
                        let label = match mode {
                            ThemeMode::Light => "Hell",
                            ThemeMode::Dark => "Dunkel",
                            ThemeMode::System => "System",
                        };
                        if ui.selectable_label(selected, label).clicked() {
                            app.settings.theme = mode;
                        }
                    }
                    ui.label(
                        RichText::new("Die Designauswahl wird sofort angewendet.")
                            .size(12.0)
                            .color(palette.muted),
                    );
                });
                ui.add_space(8.0);

                ui.checkbox(
                    &mut app.settings.check_on_startup,
                    "Automatische Projektprüfung beim Programmstart ausführen",
                );
                ui.label(
                    RichText::new(
                        "Die Prüfung ist rein lesend: Sie liest Cargo-Version, GitHub-Release, \
                         Git-Branch/Commit, nicht eingecheckte Änderungen, Release-Tag, \
                         Konfigurationsvollständigkeit, lokale Build-Artefakte und \
                         GitHub-Release-Assets. Es werden keine Git-Befehle ausgeführt, die das \
                         Repository verändern, und keine Uploads gestartet.",
                    )
                    .size(12.0)
                    .color(palette.muted),
                );
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(accent_button(&palette, "Einstellungen speichern"))
                        .clicked()
                    {
                        save_settings = true;
                    }
                    if ui.add(secondary_button("Konfigurationsordner öffnen")).clicked() {
                        open_config_dir = true;
                    }
                    if ui.add(secondary_button("Log-Ordner öffnen")).clicked() {
                        open_log_dir = true;
                    }
                });
                ui.add_space(4.0);
                key_value(
                    ui,
                    &palette,
                    "Einstellungsdatei",
                    &settings_path().display().to_string(),
                );
                key_value(
                    ui,
                    &palette,
                    "Log-Verzeichnis",
                    &log_dir().display().to_string(),
                );
            });
            ui.add_space(10.0);

            // GitHub-Token.
            card(ui, &palette, |ui| {
                section_title(ui, &palette, "GitHub-Token");
                ui.horizontal_wrapped(|ui| {
                    if app.token_present {
                        badge(
                            ui,
                            "Token verfügbar",
                            palette.success_bg,
                            palette.success_fg,
                        );
                    } else {
                        badge(
                            ui,
                            "Kein Token gespeichert",
                            palette.error_bg,
                            palette.error_fg,
                        );
                    }
                    ui.label(
                        RichText::new(format!(
                            "Windows-Anmeldeinformationsverwaltung: Dienst '{CREDENTIAL_SERVICE}', \
                             Konto '{GITHUB_TOKEN_ACCOUNT}'"
                        ))
                        .size(12.0)
                        .color(palette.muted),
                    );
                });
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Der Token wird bevorzugt in der Windows-Anmeldeinformationsverwaltung \
                             gespeichert. Alternativ liest RustBuilder die Umgebungsvariable \
                             github_token_env (und ersatzweise GITHUB_TOKEN). Tokens werden niemals \
                             in Projektkonfiguration, Cargo-Konfiguration, Quellcode, Repository, \
                             Protokoll oder Release-Verzeichnis geschrieben.",
                        )
                        .size(12.5)
                        .color(palette.muted),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);

                field_label(ui, &palette, "Neuen Token speichern (wird nicht angezeigt)");
                ui.horizontal(|ui| {
                    let width = (ui.available_width() - 160.0).max(180.0);
                    ui.add(
                        TextEdit::singleline(&mut app.token_input)
                            .password(true)
                            .hint_text("github_pat_… oder ghp_…")
                            .desired_width(width),
                    );
                    if ui
                        .add_enabled(
                            !app.token_input.trim().is_empty(),
                            accent_button(&palette, "Token speichern"),
                        )
                        .clicked()
                    {
                        store_token = true;
                    }
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(secondary_button("Token-Status aktualisieren"))
                        .clicked()
                    {
                        app.refresh_token_status();
                        if app.token_present {
                            app.settings_message =
                                Some((true, "Ein GitHub-Token ist verfügbar.".to_owned()));
                        } else {
                            app.settings_message = Some((
                                false,
                                "Kein GitHub-Token gefunden (weder Anmeldeinformationsverwaltung \
                                 noch Umgebungsvariable)."
                                    .to_owned(),
                            ));
                        }
                    }
                    if ui
                        .add(danger_button(&palette, "Gespeicherten Token löschen"))
                        .clicked()
                    {
                        delete_token = true;
                    }
                });
                ui.add_space(6.0);
                labeled_input(
                    ui,
                    &palette,
                    "github_token_env (Name der alternativen Umgebungsvariable)",
                    &mut app.settings.github_token_env,
                    DEFAULT_GITHUB_TOKEN_ENV,
                );
                ui.label(
                    RichText::new(format!(
                        "Leer lassen für die Standardvariable {DEFAULT_GITHUB_TOKEN_ENV}."
                    ))
                    .size(12.0)
                    .color(palette.muted),
                );
            });
            ui.add_space(16.0);
        });

    if pick_release_root
        && let Some(folder) = pick_folder_with_title("Release-Wurzelverzeichnis auswählen")
    {
        app.settings.release_root = folder.to_string_lossy().into_owned();
    }
    if open_release_root {
        let path = std::path::Path::new(app.settings.release_root.trim());
        if app.settings.release_root.trim().is_empty() || !path.is_dir() {
            app.settings_message = Some((
                false,
                format!(
                    "Release-Wurzelverzeichnis '{}' existiert nicht.",
                    app.settings.release_root
                ),
            ));
        } else if let Err(error) = crate::ui::open_directory(path) {
            app.settings_message = Some((false, error));
        }
    }
    if open_config_dir {
        let dir = config::config_dir();
        if let Err(error) = std::fs::create_dir_all(&dir)
            .and_then(|_| crate::ui::open_directory(&dir).map_err(std::io::Error::other))
        {
            app.settings_message = Some((
                false,
                format!("Konfigurationsordner kann nicht geöffnet werden: {error}"),
            ));
        }
    }
    if open_log_dir {
        let dir = log_dir();
        if let Err(error) = std::fs::create_dir_all(&dir)
            .map_err(std::io::Error::other)
            .and_then(|_| crate::ui::open_directory(&dir).map_err(std::io::Error::other))
        {
            app.settings_message = Some((
                false,
                format!("Log-Ordner kann nicht geöffnet werden: {error}"),
            ));
        }
    }
    if store_token {
        let token = app.token_input.trim().to_owned();
        match store_github_token(&token) {
            Ok(()) => {
                app.token_input.clear();
                app.refresh_token_status();
                app.settings_message =
                    Some((true, "GitHub-Token wurde sicher gespeichert.".to_owned()));
                app.log_info(
                    "GitHub-Token in der Windows-Anmeldeinformationsverwaltung gespeichert",
                );
            }
            Err(error) => {
                let message = format!("GitHub-Token konnte nicht gespeichert werden: {error}");
                app.settings_message = Some((false, message.clone()));
                app.log_error(&message);
            }
        }
    }
    if delete_token {
        match delete_github_token() {
            Ok(()) => {
                app.refresh_token_status();
                app.settings_message = Some((
                    true,
                    "Gespeicherter GitHub-Token wurde aus der Anmeldeinformationsverwaltung gelöscht."
                        .to_owned(),
                ));
                app.log_info("GitHub-Token aus der Windows-Anmeldeinformationsverwaltung gelöscht");
            }
            Err(error) => {
                let message = format!("GitHub-Token konnte nicht gelöscht werden: {error}");
                app.settings_message = Some((false, message.clone()));
                app.log_error(&message);
            }
        }
    }
    if save_settings {
        let saved = app.save_settings();
        if saved {
            // Token-Status nach dem Speichern der Umgebungsvariablen-Einstellung aktualisieren.
            app.refresh_token_status();
        }
    }
}
