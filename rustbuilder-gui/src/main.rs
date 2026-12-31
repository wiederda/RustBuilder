#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod ui;

use eframe::egui;

/// 64x64-RGBA-Fassung des Anwendungssymbols (aus `assets/rustbuilder.ico` erzeugt).
const ICON_RGBA: &[u8] = include_bytes!("../assets/rustbuilder-64.rgba");
const ICON_SIZE: u32 = 64;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("RustBuilder")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([960.0, 600.0])
            .with_icon(std::sync::Arc::new(egui::IconData {
                rgba: ICON_RGBA.to_vec(),
                width: ICON_SIZE,
                height: ICON_SIZE,
            })),
        ..Default::default()
    };
    eframe::run_native(
        "RustBuilder",
        options,
        Box::new(|cc| Ok(Box::new(app::RustBuilderApp::new(cc)))),
    )
}
