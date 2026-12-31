//! GUI-Seiten und gemeinsame Oberflächenelemente.

pub mod build;
pub mod dashboard;
pub mod log;
pub mod projects;
pub mod publish;
pub mod settings;
pub mod theme;

use crate::app::{Page, RustBuilderApp};
use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Layout, Margin, Response, RichText, Stroke, Ui,
};
use rustbuilder_core::StatusFlag;
use theme::Palette;

/// Zeichnet Seitenleiste und aktuelle Seite.
pub fn app_ui(app: &mut RustBuilderApp, ui: &mut Ui) {
    let palette = theme::palette(ui);

    egui::Panel::left("rustbuilder_navigation")
        .frame(
            Frame::new()
                .fill(palette.sidebar)
                .inner_margin(Margin::same(14)),
        )
        .resizable(false)
        .exact_size(214.0)
        .show(ui, |ui| {
            ui.add_space(8.0);
            ui.label(
                RichText::new("RustBuilder")
                    .size(22.0)
                    .strong()
                    .color(palette.accent),
            );
            ui.label(
                RichText::new("Build & Release-Manager")
                    .size(12.5)
                    .color(palette.muted),
            );
            ui.add_space(18.0);

            for page in Page::ALL {
                let selected = app.page == page;
                let text_color = if selected {
                    palette.accent
                } else {
                    palette.text
                };
                let label = RichText::new(format!("  {}   {}", page.icon(), page.label()))
                    .size(14.5)
                    .color(text_color);
                let fill = if selected {
                    palette.accent_soft
                } else {
                    Color32::TRANSPARENT
                };
                let button = egui::Button::new(label)
                    .fill(fill)
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(7))
                    .min_size(egui::vec2(ui.available_width(), 38.0));
                if ui.add(button).clicked() {
                    app.navigate(page);
                }
                ui.add_space(3.0);
            }

            ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                ui.label(
                    RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION")))
                        .size(11.5)
                        .color(palette.muted),
                );
                ui.label(
                    RichText::new(format!("Design: {}", app.settings.theme.label()))
                        .size(11.5)
                        .color(palette.muted),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!("Release: {}", app.settings.release_root))
                        .size(11.5)
                        .color(palette.muted),
                );
                if let Some(job) = &app.status_job {
                    ui.label(
                        RichText::new(format!(
                            "Projektprüfung läuft ({}/{})",
                            job.completed, job.total
                        ))
                        .size(11.5)
                        .color(palette.accent),
                    );
                }
            });
        });

    egui::CentralPanel::default()
        .frame(Frame::new().fill(palette.bg).inner_margin(Margin::same(22)))
        .show(ui, |ui| match app.page {
            Page::Dashboard => dashboard::show(app, ui),
            Page::Projects => projects::show(app, ui),
            Page::Build => build::show(app, ui),
            Page::Publish => publish::show(app, ui),
            Page::Log => log::show(app, ui),
            Page::Settings => settings::show(app, ui),
        });
}

/// Seitenüberschrift mit Untertitel.
pub fn page_header(ui: &mut Ui, palette: &Palette, title: &str, subtitle: &str) {
    ui.label(RichText::new(title).size(23.0).strong().color(palette.text));
    ui.label(RichText::new(subtitle).size(13.0).color(palette.muted));
    ui.add_space(6.0);
}

/// Karte mit Rahmen und abgerundeten Ecken.
pub fn card<R>(ui: &mut Ui, palette: &Palette, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(palette.card)
        .stroke(Stroke::new(1.0, palette.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui)
        })
        .inner
}

/// Karte mit alternativer Hintergrundfarbe.
pub fn sub_card<R>(ui: &mut Ui, palette: &Palette, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(palette.card_alt)
        .stroke(Stroke::new(1.0, palette.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui)
        })
        .inner
}

pub fn section_title(ui: &mut Ui, palette: &Palette, text: &str) {
    ui.label(RichText::new(text).size(16.0).strong().color(palette.text));
}

pub fn field_label(ui: &mut Ui, palette: &Palette, text: &str) {
    ui.label(RichText::new(text).size(12.5).color(palette.muted));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerKind {
    Success,
    Error,
    Warning,
    Info,
}

impl BannerKind {
    pub fn colors(self, palette: &Palette) -> (Color32, Color32) {
        match self {
            BannerKind::Success => (palette.success_bg, palette.success_fg),
            BannerKind::Error => (palette.error_bg, palette.error_fg),
            BannerKind::Warning => (palette.warn_bg, palette.warn_fg),
            BannerKind::Info => (palette.info_bg, palette.info_fg),
        }
    }
}

/// Hinweisbanner über die gesamte Breite.
pub fn banner(ui: &mut Ui, palette: &Palette, kind: BannerKind, text: &str) {
    let (bg, fg) = kind.colors(palette);
    Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                egui::Label::new(RichText::new(text).color(fg).size(13.5))
                    .wrap()
                    .selectable(true),
            );
        });
}

pub fn badge(ui: &mut Ui, text: &str, bg: Color32, fg: Color32) {
    Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(9, 4))
        .show(ui, |ui| {
            ui.label(RichText::new(text).color(fg).size(12.5).strong());
        });
}

pub fn flag_colors(flag: StatusFlag, palette: &Palette) -> (Color32, Color32) {
    match flag {
        StatusFlag::UpToDate => (palette.success_bg, palette.success_fg),
        StatusFlag::LocalChanges => (palette.warn_bg, palette.warn_fg),
        StatusFlag::NoReleaseYet | StatusFlag::NotPublished => (palette.info_bg, palette.info_fg),
        StatusFlag::IncompleteRelease | StatusFlag::ConfigIncomplete => {
            (palette.error_bg, palette.error_fg)
        }
        StatusFlag::GitHubUnreachable | StatusFlag::AuthFailed => {
            (palette.error_bg, palette.error_fg)
        }
    }
}

/// Zeigt mehrere Statusangaben nebeneinander an.
pub fn status_badges(ui: &mut Ui, palette: &Palette, flags: &[StatusFlag]) {
    if flags.is_empty() {
        ui.label(
            RichText::new("Keine Statusangabe")
                .size(12.5)
                .color(palette.muted),
        );
        return;
    }
    ui.horizontal_wrapped(|ui| {
        for flag in flags {
            let (bg, fg) = flag_colors(*flag, palette);
            badge(ui, flag.label(), bg, fg);
            ui.add_space(2.0);
        }
    });
}

/// Hervorgehobene Hauptschaltfläche.
pub fn accent_button(palette: &Palette, text: &str) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(text.to_owned())
            .color(palette.accent_text)
            .strong(),
    )
    .fill(palette.accent)
    .stroke(Stroke::NONE)
    .corner_radius(CornerRadius::same(7))
    .min_size(egui::vec2(0.0, 34.0))
}

pub fn secondary_button(text: &str) -> egui::Button<'static> {
    egui::Button::new(text.to_owned())
        .corner_radius(CornerRadius::same(7))
        .min_size(egui::vec2(0.0, 32.0))
}

pub fn danger_button(palette: &Palette, text: &str) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(text.to_owned())
            .color(palette.error_fg)
            .strong(),
    )
    .fill(palette.error_bg)
    .stroke(Stroke::new(1.0, palette.error_fg))
    .corner_radius(CornerRadius::same(7))
    .min_size(egui::vec2(0.0, 32.0))
}

/// Einzelne Text-Eingabezeile mit Beschriftung.
pub fn labeled_input(
    ui: &mut Ui,
    palette: &Palette,
    label: &str,
    value: &mut String,
    hint: &str,
) -> Response {
    field_label(ui, palette, label);
    ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(hint)
            .desired_width(f32::INFINITY),
    )
}

/// Mehrzeilige Text-Eingabe mit Beschriftung.
pub fn labeled_multiline(
    ui: &mut Ui,
    palette: &Palette,
    label: &str,
    value: &mut String,
    rows: usize,
    hint: &str,
) -> Response {
    field_label(ui, palette, label);
    ui.add(
        egui::TextEdit::multiline(value)
            .hint_text(hint)
            .desired_rows(rows)
            .desired_width(f32::INFINITY),
    )
}

/// Schlüssel-Wert-Zeile.
pub fn key_value(ui: &mut Ui, palette: &Palette, key: &str, value: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(format!("{key}:"))
                .size(13.0)
                .color(palette.muted),
        );
        ui.add(
            egui::Label::new(RichText::new(value).size(13.0).color(palette.text))
                .wrap()
                .selectable(true),
        );
    });
}

/// Monospace-Block für Code, Pfade oder Ausgaben.
pub fn code_block(ui: &mut Ui, palette: &Palette, text: &str) {
    Frame::new()
        .fill(palette.code_bg)
        .stroke(Stroke::new(1.0, palette.border))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                egui::Label::new(
                    RichText::new(text)
                        .monospace()
                        .size(12.5)
                        .color(palette.text),
                )
                .wrap()
                .selectable(true),
            );
        });
}

/// Formatiert eine Bytegröße für die Anzeige.
pub fn format_size(bytes: u64) -> String {
    rust_core_filesystem::size_format::format_bytes_compact(bytes)
}

/// Öffnet ein Verzeichnis über die Plattformfunktionen des Rust-Core.
pub fn open_directory(path: &std::path::Path) -> Result<(), String> {
    let text = path.to_string_lossy();
    let target = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(|| path.to_path_buf())
    };
    if !target.exists() {
        return Err(format!(
            "Verzeichnis '{}' existiert nicht",
            target.display()
        ));
    }
    rust_core_platform::os_functions::open_directory(&target.to_string_lossy())
        .map_err(|error| format!("Verzeichnis '{text}' kann nicht geöffnet werden: {error}"))
}
