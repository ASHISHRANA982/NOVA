#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod analytics;
mod cleaner;
mod fs_ops;
mod search;
mod theme;
mod ui;

use eframe::egui;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1240.0, 780.0])
            .with_title("OmniNova Explorer"),
        ..Default::default()
    };

    eframe::run_native(
        "OmniNova Explorer",
        options,
        Box::new(|cc| {
            theme::apply_dark_theme(&cc.egui_ctx);
            Ok(Box::new(ui::ExplorerApp::default()))
        }),
    )
}
