// Hide the console window on Windows release builds.
#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]

mod analytics;
mod app;
mod cleaner;
mod clipboard;
mod config;
mod index;
mod mtp;
mod pdf;
mod explorer;
mod fsops;
mod search;
mod theme;
mod updater;
mod protect;
mod zipops;
mod panels;
mod util;
mod widgets;

fn main() -> eframe::Result<()> {
    let icon = image::load_from_memory(include_bytes!("../assets/logo.png")).ok().map(|i| {
        let rgba = i.to_rgba8();
        egui::IconData { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw() }
    });
    let mut vb = egui::ViewportBuilder::default()
            .with_title("Ashish Explorer")
            .with_inner_size([1360.0, 840.0])
            .with_min_inner_size([900.0, 560.0]);
    if let Some(i) = icon {
        vb = vb.with_icon(i);
    }
    let options = eframe::NativeOptions { viewport: vb, ..Default::default() };
    eframe::run_native(
        "Ashish Explorer",
        options,
        Box::new(|cc| Ok(Box::new(app::AshishApp::new(cc)))),
    )
}
