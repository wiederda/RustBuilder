//! Seite „Protokoll“: Anzeige der RustBuilder-Protokollmeldungen und Zugriff
//! auf das Log-Verzeichnis.

use crate::app::{LogEntry, RustBuilderApp};
use crate::ui::theme::{self, Palette};
use crate::ui::{
    BannerKind, accent_button, banner, card, key_value, page_header, secondary_button,
    section_title,
};
use eframe::egui::{self, RichText, TextEdit, Ui};
use rust_core_platform::os_functions::{open_directory as platform_open_directory, open_file};
use rustbuilder_core::{log_dir, log_file};

#[derive(Debug, Clone)]
struct LogView {
    level: String,
    search: String,
    auto_scroll: bool,
}

impl Default for LogView {
    fn default() -> Self {
        Self {
            level: "Alle".to_owned(),
            search: String::new(),
            auto_scroll: true,
        }
    }
}

const LEVELS: [&str; 4] = ["Alle", "INFO", "WARN", "ERROR"];

pub fn show(app: &mut RustBuilderApp, ui: &mut Ui) {
    let palette = theme::palette(ui);
    page_header(
        ui,
        &palette,
        "Protokoll",
        "Projektprüfungen, Builds, Cargo-Ausgaben, Kopieren, Archivierung, Prüfsummen, GitHub-Aufrufe (ohne Tokens) und Fehler.",
    );

    let view_id = egui::Id::unique("rustbuilder_log_view");
    let mut view: LogView = ui
        .data(|data| data.get_temp::<LogView>(view_id))
        .unwrap_or_default();

    let directory = log_dir();
    let file = latest_log_file(&directory);
    let entries = app.log.snapshot();

    let mut open_log_directory = false;
    let mut open_log_file = false;

    card(ui, &palette, |ui| {
        section_title(ui, &palette, "Protokolldatei");
        key_value(
            ui,
            &palette,
            "Log-Verzeichnis",
            &directory.display().to_string(),
        );
        key_value(
            ui,
            &palette,
            "Aktuelle Log-Datei (stündliche Rotation)",
            &file
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "(noch keine Log-Datei vorhanden)".to_owned()),
        );
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add(accent_button(&palette, "Log-Verzeichnis öffnen"))
                .clicked()
            {
                open_log_directory = true;
            }
            if ui.add(secondary_button("Log-Datei öffnen")).clicked() {
                open_log_file = true;
            }
            if ui
                .add(secondary_button("Log-Ordner-Pfad kopieren"))
                .clicked()
            {
                ui.ctx().copy_text(directory.display().to_string());
            }
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Alle Meldungen werden über den Rust-Core protokolliert und in die Log-Datei \
                 geschrieben. GitHub-Tokens werden niemals protokolliert.",
            )
            .size(12.0)
            .color(palette.muted),
        );
    });
    ui.add_space(10.0);

    let mut open_directory_error: Option<String> = None;
    if open_log_directory && let Err(error) = open_log_directory_checked(&directory) {
        open_directory_error = Some(error);
    }
    if open_log_file {
        match &file {
            None => {
                open_directory_error = Some(format!(
                    "Im Log-Verzeichnis '{}' existiert noch keine Log-Datei.",
                    directory.display()
                ));
            }
            Some(path) => {
                if let Err(error) = open_file(&path.to_string_lossy()) {
                    open_directory_error = Some(format!(
                        "Log-Datei '{}' kann nicht geöffnet werden: {error}",
                        path.display()
                    ));
                }
            }
        }
    }
    if let Some(error) = open_directory_error {
        app.log_warn(&error);
        banner(ui, &palette, BannerKind::Warning, &error);
        ui.add_space(6.0);
    }

    card(ui, &palette, |ui| {
        ui.horizontal_wrapped(|ui| {
            section_title(ui, &palette, "Meldungen");
            ui.add_space(6.0);
            egui::ComboBox::from_id_salt("log_level_filter")
                .selected_text(view.level.clone())
                .width(110.0)
                .show_ui(ui, |ui| {
                    for level in LEVELS {
                        ui.selectable_value(&mut view.level, level.to_owned(), level);
                    }
                });
            ui.add(
                TextEdit::singleline(&mut view.search)
                    .hint_text("Suche im Protokoll …")
                    .desired_width(220.0),
            );
            ui.checkbox(&mut view.auto_scroll, "Automatisch scrollen");
            if ui.add(secondary_button("Anzeige leeren")).clicked() {
                app.log.clear();
            }
        });
        ui.add_space(6.0);

        let filtered: Vec<&LogEntry> = entries
            .iter()
            .filter(|entry| {
                (view.level == "Alle" || entry.level.eq_ignore_ascii_case(&view.level))
                    && (view.search.trim().is_empty()
                        || entry
                            .message
                            .to_lowercase()
                            .contains(&view.search.trim().to_lowercase()))
            })
            .collect();

        ui.label(
            RichText::new(format!(
                "{} von {} Meldungen (Anzeige im Speicher, maximal 4000 Einträge)",
                filtered.len(),
                entries.len()
            ))
            .size(12.0)
            .color(palette.muted),
        );
        ui.add_space(4.0);

        let available_height = ui.available_height().max(220.0);
        egui::ScrollArea::vertical()
            .id_salt("log_scroll")
            .auto_shrink([false; 2])
            .max_height(available_height)
            .stick_to_bottom(view.auto_scroll)
            .show(ui, |ui| {
                if filtered.is_empty() {
                    ui.label(
                        RichText::new("Keine Meldungen entsprechen dem Filter.")
                            .color(palette.muted),
                    );
                    return;
                }
                for entry in &filtered {
                    let color = level_color(&entry.level, &palette);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(&entry.time)
                                .monospace()
                                .size(12.0)
                                .color(palette.muted),
                        );
                        ui.label(
                            RichText::new(format!("{:<5}", entry.level))
                                .monospace()
                                .size(12.0)
                                .color(color),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(&entry.message)
                                    .monospace()
                                    .size(12.5)
                                    .color(palette.text),
                            )
                            .wrap()
                            .selectable(true),
                        );
                    });
                }
            });
        ui.add_space(6.0);
        if ui
            .add(secondary_button("Gefilterte Meldungen kopieren"))
            .clicked()
        {
            let text = filtered
                .iter()
                .map(|entry| format!("[{}] {:<5} {}", entry.time, entry.level, entry.message))
                .collect::<Vec<_>>()
                .join("\n");
            ui.ctx().copy_text(text);
        }
    });

    ui.data_mut(|data| data.insert_temp(view_id, view));
}

/// Liefert die neueste Log-Datei im Log-Verzeichnis.
///
/// Der Dateilogger des Rust-Core rotiert stündlich und hängt dafür einen
/// Zeitstempel an den Dateinamen an (`rustbuilder.log.JJJJ-MM-TT-HH`).
fn latest_log_file(directory: &std::path::Path) -> Option<std::path::PathBuf> {
    let prefix = log_file()
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())?;
    let entries = std::fs::read_dir(directory).ok()?;
    entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .file_name()
                    .map(|name| name.to_string_lossy().starts_with(&prefix))
                    .unwrap_or(false)
        })
        .max_by(|left, right| left.file_name().cmp(&right.file_name()))
}

fn open_log_directory_checked(directory: &std::path::Path) -> Result<(), String> {
    if !directory.is_dir() {
        let _ = std::fs::create_dir_all(directory);
    }
    if !directory.is_dir() {
        return Err(format!(
            "Log-Verzeichnis '{}' existiert nicht und konnte nicht erstellt werden.",
            directory.display()
        ));
    }
    platform_open_directory(&directory.to_string_lossy())
        .map_err(|error| format!("Log-Verzeichnis kann nicht geöffnet werden: {error}"))
}

fn level_color(level: &str, palette: &Palette) -> egui::Color32 {
    let upper = level.to_ascii_uppercase();
    if upper.contains("ERROR") || upper.starts_with('E') {
        palette.error_fg
    } else if upper.contains("WARN") || upper.starts_with('W') {
        palette.warn_fg
    } else {
        palette.info_fg
    }
}
