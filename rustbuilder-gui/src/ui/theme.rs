//! Farbpalette und Stil der Anwendung (hell/dunkel).

use eframe::egui::{self, Color32, FontId, TextStyle};
use rustbuilder_core::ThemeMode;

/// Farben für das aktive Design.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg: Color32,
    pub sidebar: Color32,
    pub card: Color32,
    pub card_alt: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub accent_text: Color32,
    pub accent_soft: Color32,
    pub success_bg: Color32,
    pub success_fg: Color32,
    pub error_bg: Color32,
    pub error_fg: Color32,
    pub warn_bg: Color32,
    pub warn_fg: Color32,
    pub info_bg: Color32,
    pub info_fg: Color32,
    pub neutral_bg: Color32,
    pub neutral_fg: Color32,
    pub code_bg: Color32,
}

impl Palette {
    pub fn light() -> Self {
        Self {
            bg: Color32::from_rgb(243, 245, 248),
            sidebar: Color32::from_rgb(252, 252, 253),
            card: Color32::from_rgb(255, 255, 255),
            card_alt: Color32::from_rgb(247, 249, 251),
            border: Color32::from_rgb(216, 221, 228),
            text: Color32::from_rgb(27, 32, 40),
            muted: Color32::from_rgb(97, 106, 118),
            accent: Color32::from_rgb(24, 103, 192),
            accent_text: Color32::from_rgb(255, 255, 255),
            accent_soft: Color32::from_rgb(222, 236, 252),
            success_bg: Color32::from_rgb(222, 243, 226),
            success_fg: Color32::from_rgb(26, 107, 48),
            error_bg: Color32::from_rgb(253, 228, 230),
            error_fg: Color32::from_rgb(164, 32, 40),
            warn_bg: Color32::from_rgb(253, 242, 216),
            warn_fg: Color32::from_rgb(140, 88, 8),
            info_bg: Color32::from_rgb(224, 238, 253),
            info_fg: Color32::from_rgb(24, 86, 156),
            neutral_bg: Color32::from_rgb(235, 238, 242),
            neutral_fg: Color32::from_rgb(68, 76, 86),
            code_bg: Color32::from_rgb(240, 243, 246),
        }
    }

    pub fn dark() -> Self {
        Self {
            bg: Color32::from_rgb(24, 27, 32),
            sidebar: Color32::from_rgb(31, 35, 41),
            card: Color32::from_rgb(35, 39, 46),
            card_alt: Color32::from_rgb(41, 46, 54),
            border: Color32::from_rgb(60, 67, 78),
            text: Color32::from_rgb(233, 237, 243),
            muted: Color32::from_rgb(154, 163, 175),
            accent: Color32::from_rgb(88, 162, 255),
            accent_text: Color32::from_rgb(10, 22, 38),
            accent_soft: Color32::from_rgb(35, 62, 98),
            success_bg: Color32::from_rgb(28, 62, 40),
            success_fg: Color32::from_rgb(134, 219, 154),
            error_bg: Color32::from_rgb(74, 35, 40),
            error_fg: Color32::from_rgb(255, 150, 156),
            warn_bg: Color32::from_rgb(76, 58, 24),
            warn_fg: Color32::from_rgb(248, 202, 110),
            info_bg: Color32::from_rgb(28, 58, 94),
            info_fg: Color32::from_rgb(148, 200, 255),
            neutral_bg: Color32::from_rgb(52, 58, 67),
            neutral_fg: Color32::from_rgb(204, 212, 223),
            code_bg: Color32::from_rgb(20, 23, 28),
        }
    }
}

/// Liefert die Palette passend zum aktuellen egui-Theme.
pub fn palette(ui: &egui::Ui) -> Palette {
    if ui.visuals().dark_mode {
        Palette::dark()
    } else {
        Palette::light()
    }
}

/// Wendet das gewählte Theme auf den egui-Kontext an.
pub fn apply(ctx: &egui::Context, mode: ThemeMode) {
    match mode {
        ThemeMode::System => ctx.set_theme(egui::ThemePreference::System),
        ThemeMode::Light => ctx.set_theme(egui::ThemePreference::Light),
        ThemeMode::Dark => ctx.set_theme(egui::ThemePreference::Dark),
    }
}

/// Installiert konsistente Abstände und Schriftgrößen.
pub fn install_style(ctx: &egui::Context) {
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, 7.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size.y = 30.0;
        style.spacing.window_margin = egui::Margin::same(8);
        style.visuals.window_corner_radius = egui::CornerRadius::same(8);
        style.visuals.menu_corner_radius = egui::CornerRadius::same(8);
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(14.5));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(14.5));
        style
            .text_styles
            .insert(TextStyle::Heading, FontId::proportional(22.0));
        style
            .text_styles
            .insert(TextStyle::Small, FontId::proportional(12.0));
        style
            .text_styles
            .insert(TextStyle::Monospace, FontId::monospace(13.0));
    });
}
