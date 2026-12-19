// Hide the console window on Windows release builds.
#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]

mod analytics;
mod app;
mod cleaner;
mod config;
mod explorer;
mod fsops;
mod search;
mod theme;
mod util;
mod widgets;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Nova Files")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([960.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Nova Files",
        options,
        Box::new(|cc| Ok(Box::new(app::NovaApp::new(cc)))),
    )
}
