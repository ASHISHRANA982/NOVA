use crate::analytics::{scan_folder_sizes, FolderUsage};
use crate::cleaner::{find_duplicates, scan_temp_candidates, CleanCandidate};
use crate::fs_ops::{
    copy_entry, create_folder, format_bytes, list_drives, move_to_recycle_bin, read_dir_entries,
    rename_entry, reveal_in_explorer, DriveInfo, FsEntry,
};
use crate::search::{run_search, CategoryFilter, SearchHit, SearchQuery};
use crate::theme::{ACCENT_PURPLE, ACCENT_TEAL, CARD_DARK, TEXT_MUTED};
use egui::{Color32, RichText, ScrollArea, Ui};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

#[derive(PartialEq, Clone, Copy)]
pub enum Tab {
    Dashboard,
    Explorer,
    Search,
    Analytics,
    Cleaner,
}

pub struct ExplorerApp {
    tab: Tab,
    drives: Vec<DriveInfo>,
    current_dir: PathBuf,
    history: Vec<PathBuf>,
    history_idx: usize,
    entries: Vec<FsEntry>,
    selected: Option<PathBuf>,
    clipboard: Option<PathBuf>,
    show_hidden: bool,
    status_msg: String,

    new_folder_name: String,
    rename_input: String,

    // OmniSearch state
    search_root: PathBuf,
    search_text: String,
    search_ext: String,
    search_min_mb: String,
    search_max_mb: String,
    search_cat: CategoryFilter,
    search_hits: Vec<SearchHit>,
    scanned_counter: Arc<AtomicUsize>,

    // Analytics state
    analytics_root: PathBuf,
    analytics_total: u64,
    analytics_rows: Vec<FolderUsage>,

    // Cleaner & Duplicates state
    clean_items: Vec<CleanCandidate>,
    duplicates: Vec<Vec<PathBuf>>,
}

impl Default for ExplorerApp {
    fn default() -> Self {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("C:\\"));
        let drives = list_drives();
        let entries = read_dir_entries(&home, false).unwrap_or_default();
        Self {
            tab: Tab::Dashboard,
            drives,
            current_dir: home.clone(),
            history: vec![home.clone()],
            history_idx: 0,
            entries,
            selected: None,
            clipboard: None,
            show_hidden: false,
            status_msg: "Ready".into(),
            new_folder_name: "New Folder".into(),
            rename_input: String::new(),
            search_root: PathBuf::from("C:\\"),
            search_text: String::new(),
            search_ext: String::new(),
            search_min_mb: String::new(),
            search_max_mb: String::new(),
            search_cat: CategoryFilter::All,
            search_hits: Vec::new(),
            scanned_counter: Arc::new(AtomicUsize::new(0)),
            analytics_root: home.clone(),
            analytics_total: 0,
            analytics_rows: Vec::new(),
            clean_items: scan_temp_candidates(),
            duplicates: Vec::new(),
        }
    }
}

impl ExplorerApp {
    fn navigate(&mut self, path: PathBuf, push_hist: bool) {
        if !path.exists() {
            self.status_msg = format!("Path not found: {}", path.display());
            return;
        }
        match read_dir_entries(&path, self.show_hidden) {
            Ok(list) => {
                self.entries = list;
                self.current_dir = path.clone();
                self.selected = None;
                if push_hist {
                    self.history.truncate(self.history_idx + 1);
                    self.history.push(path);
                    self.history_idx = self.history.len() - 1;
                }
            }
            Err(e) => self.status_msg = format!("Error: {e}"),
        }
    }

    fn draw_sidebar(&mut self, ui: &mut Ui) {
        ui.set_min_width(190.0);
        ui.add_space(10.0);
        ui.label(RichText::new("OmniNova").size(18.0).strong().color(ACCENT_TEAL));
        ui.label(RichText::new("Rust File System").size(11.0).color(TEXT_MUTED));
        ui.add_space(14.0);

        for (tab, label) in [
            (Tab::Dashboard, "Dashboard"),
            (Tab::Explorer, "Explorer"),
            (Tab::Search, "OmniSearch"),
            (Tab::Analytics, "Analytics"),
            (Tab::Cleaner, "Cleaner & Dupes"),
        ] {
            let active = self.tab == tab;
            if ui.selectable_label(active, label).clicked() {
                self.tab = tab;
            }
        }

        ui.separator();
        ui.label(RichText::new("Drives").size(12.0).color(TEXT_MUTED));
        let mut clicked_drive = None;
        for d in &self.drives {
            if ui.button(&d.mount).clicked() {
                clicked_drive = Some(PathBuf::from(&d.mount));
            }
        }
        if let Some(path) = clicked_drive {
            self.tab = Tab::Explorer;
            self.navigate(path, true);
        }
    }

    fn draw_dashboard(&mut self, ui: &mut Ui) {
        ui.heading("My Documents & Storage");
        ui.add_space(8.0);

        ui.columns(3, |cols| {
            let quick = [
                ("Documents", dirs::document_dir()),
                ("Downloads", dirs::download_dir()),
                ("Pictures", dirs::picture_dir()),
            ];
            for (i, (title, p)) in quick.iter().enumerate() {
                egui::Frame::NONE
                    .fill(CARD_DARK)
                    .corner_radius(12.0)
                    .inner_margin(14.0)
                    .show(&mut cols[i], |ui| {
                        ui.label(RichText::new(*title).strong().size(15.0));
                        if let Some(dir) = p {
                            ui.label(
                                RichText::new(dir.display().to_string())
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                            );
                            if ui.button("Open").clicked() {
                                self.tab = Tab::Explorer;
                                self.navigate(dir.clone(), true);
                            }
                        }
                    });
            }
        });

        ui.add_space(14.0);
        ui.label(RichText::new("Drive Usage").strong().size(15.0));
        for d in &self.drives {
            let ratio = if d.total_bytes == 0 {
                0.0
            } else {
                (d.used_bytes as f32 / d.total_bytes as f32).clamp(0.0, 1.0)
            };
            egui::Frame::NONE
                .fill(CARD_DARK)
                .corner_radius(10.0)
                .inner_margin(12.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&d.mount).strong());
                        ui.label(format!(
                            "{} / {} ({:.0}%)",
                            format_bytes(d.used_bytes),
                            format_bytes(d.total_bytes),
                            ratio * 100.0
                        ));
                    });
                    ui.add(egui::ProgressBar::new(ratio).fill(ACCENT_PURPLE));
                });
            ui.add_space(6.0);
        }
    }

    fn draw_explorer(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if ui.button("◀").clicked() && self.history_idx > 0 {
                self.history_idx -= 1;
                let p = self.history[self.history_idx].clone();
                self.navigate(p, false);
            }
            if ui.button("▶").clicked() && self.history_idx + 1 < self.history.len() {
                self.history_idx += 1;
                let p = self.history[self.history_idx].clone();
                self.navigate(p, false);
            }
            if ui.button("▲ Up").clicked() {
                if let Some(parent) = self.current_dir.parent().map(|p| p.to_path_buf()) {
                    self.navigate(parent, true);
                }
            }
            ui.label(self.current_dir.display().to_string());
            ui.checkbox(&mut self.show_hidden, "Hidden");
        });

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.text_edit_singleline(&mut self.new_folder_name);
            if ui.button("+ Folder").clicked() {
                if let Err(e) = create_folder(&self.current_dir, &self.new_folder_name) {
                    self.status_msg = e;
                } else {
                    self.navigate(self.current_dir.clone(), false);
                }
            }
            if let Some(sel) = self.selected.clone() {
                if ui.button("Open").clicked() {
                    if sel.is_dir() {
                        self.navigate(sel.clone(), true);
                    } else {
                        let _ = open::that(&sel);
                    }
                }
                if ui.button("Reveal").clicked() {
                    reveal_in_explorer(&sel);
                }
                if ui.button("Copy").clicked() {
                    self.clipboard = Some(sel.clone());
                    self.status_msg = format!("Copied {}", sel.display());
                }
                if ui.button("Recycle").clicked() {
                    match move_to_recycle_bin(&sel) {
                        Ok(_) => {
                            self.status_msg = "Moved to Recycle Bin".into();
                            self.navigate(self.current_dir.clone(), false);
                        }
                        Err(e) => self.status_msg = e,
                    }
                }
                ui.text_edit_singleline(&mut self.rename_input);
                if ui.button("Rename").clicked() && !self.rename_input.trim().is_empty() {
                    match rename_entry(&sel, self.rename_input.trim()) {
                        Ok(_) => self.navigate(self.current_dir.clone(), false),
                        Err(e) => self.status_msg = e,
                    }
                }
            }
            if let Some(clip) = self.clipboard.clone() {
                if ui.button("Paste Here").clicked() {
                    if let Err(e) = copy_entry(&clip, &self.current_dir) {
                        self.status_msg = e;
                    } else {
                        self.navigate(self.current_dir.clone(), false);
                    }
                }
            }
        });

        ui.separator();
        ScrollArea::vertical().show(ui, |ui| {
            for entry in self.entries.clone() {
                let is_sel = self.selected.as_ref() == Some(&entry.path);
                let icon = if entry.is_dir { "📁" } else { "📄" };
                ui.horizontal(|ui| {
                    let resp = ui.selectable_label(is_sel, format!("{icon} {}", entry.name));
                    if resp.clicked() {
                        self.selected = Some(entry.path.clone());
                        self.rename_input = entry.name.clone();
                    }
                    if resp.double_clicked() {
                        if entry.is_dir {
                            self.navigate(entry.path.clone(), true);
                        } else {
                            let _ = open::that(&entry.path);
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(&entry.modified).size(11.0).color(TEXT_MUTED));
                        if !entry.is_dir {
                            ui.label(
                                RichText::new(format_bytes(entry.size))
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                            );
                        }
                    });
                });
            }
        });
    }

    fn draw_search(&mut self, ui: &mut Ui) {
        ui.heading("OmniSearch");
        let scanned = self.scanned_counter.load(Ordering::Relaxed);
        ui.label(
            RichText::new(format!("Scanned files this session: {scanned}")).color(ACCENT_TEAL),
        );
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            ui.label("Root:");
            let mut s = self.search_root.to_string_lossy().to_string();
            if ui.text_edit_singleline(&mut s).changed() {
                self.search_root = PathBuf::from(s);
            }
            ui.label("Name:");
            ui.text_edit_singleline(&mut self.search_text);
            ui.label("Ext:");
            ui.text_edit_singleline(&mut self.search_ext);
        });

        ui.horizontal(|ui| {
            ui.label("Min MB:");
            ui.text_edit_singleline(&mut self.search_min_mb);
            ui.label("Max MB:");
            ui.text_edit_singleline(&mut self.search_max_mb);

            for (cat, label) in [
                (CategoryFilter::All, "All"),
                (CategoryFilter::Apps, "Apps"),
                (CategoryFilter::Media, "Media"),
                (CategoryFilter::Docs, "Docs"),
                (CategoryFilter::Archives, "Archives"),
            ] {
                if ui.selectable_label(self.search_cat == cat, label).clicked() {
                    self.search_cat = cat;
                }
            }

            if ui.button("Search").clicked() {
                let q = SearchQuery {
                    root: self.search_root.clone(),
                    text: self.search_text.clone(),
                    extension: self.search_ext.clone(),
                    min_mb: self.search_min_mb.parse().ok(),
                    max_mb: self.search_max_mb.parse().ok(),
                    category: self.search_cat.clone(),
                    max_results: 500,
                };
                self.search_hits = run_search(&q, self.scanned_counter.clone());
            }
        });

        ui.separator();
        ScrollArea::vertical().show(ui, |ui| {
            for hit in &self.search_hits {
                ui.horizontal(|ui| {
                    ui.label(format!("{} ({})", hit.path.display(), format_bytes(hit.size)));
                    if ui.button("Open").clicked() {
                        let _ = open::that(&hit.path);
                    }
                    if ui.button("Folder").clicked() {
                        reveal_in_explorer(&hit.path);
                    }
                });
            }
        });
    }

    fn draw_analytics(&mut self, ui: &mut Ui) {
        ui.heading("Space Analytics");
        ui.horizontal(|ui| {
            let mut s = self.analytics_root.to_string_lossy().to_string();
            if ui.text_edit_singleline(&mut s).changed() {
                self.analytics_root = PathBuf::from(s);
            }
            if ui.button("Scan").clicked() {
                let (total, rows) = scan_folder_sizes(&self.analytics_root);
                self.analytics_total = total;
                self.analytics_rows = rows;
            }
        });
        ui.label(format!("Total scanned: {}", format_bytes(self.analytics_total)));
        ui.separator();

        for row in &self.analytics_rows {
            let ratio = if self.analytics_total == 0 {
                0.0
            } else {
                (row.bytes as f32 / self.analytics_total as f32).clamp(0.0, 1.0)
            };
            ui.label(format!("{} — {}", row.path.display(), format_bytes(row.bytes)));
            ui.add(egui::ProgressBar::new(ratio).fill(ACCENT_TEAL));
        }
    }

    fn draw_cleaner(&mut self, ui: &mut Ui) {
        ui.heading("Cleaner & Duplicate Finder");
        ui.horizontal(|ui| {
            if ui.button("Rescan Cache").clicked() {
                self.clean_items = scan_temp_candidates();
            }
            if ui.button("Clean Selected").clicked() {
                for item in &mut self.clean_items {
                    if item.selected {
                        let _ = std::fs::remove_dir_all(&item.path);
                        item.bytes = 0;
                        item.selected = false;
                    }
                }
                self.status_msg = "Cleaned selected cache directories".into();
            }
            if ui.button("Find Duplicates (Current Dir)").clicked() {
                self.duplicates = find_duplicates(&self.current_dir, 2000);
            }
        });

        ui.separator();
        for item in &mut self.clean_items {
            ui.checkbox(
                &mut item.selected,
                format!(
                    "{} ({}) — {}",
                    item.label,
                    format_bytes(item.bytes),
                    item.path.display()
                ),
            );
        }

        ui.separator();
        ui.label(RichText::new(format!("Duplicate groups: {}", self.duplicates.len())).strong());
        for group in &self.duplicates {
            egui::Frame::NONE
                .fill(CARD_DARK)
                .inner_margin(8.0)
                .show(ui, |ui| {
                    for p in group {
                        ui.label(p.display().to_string());
                    }
                });
        }
    }
}

impl eframe::App for ExplorerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        ui.horizontal(|ui| {
            // Left sidebar
            ui.vertical(|ui| {
                self.draw_sidebar(ui);
            });
            ui.separator();

            // Right main area
            ui.vertical(|ui| {
                egui::CentralPanel::default().show(ui, |ui| match self.tab {
                    Tab::Dashboard => self.draw_dashboard(ui),
                    Tab::Explorer => self.draw_explorer(ui),
                    Tab::Search => self.draw_search(ui),
                    Tab::Analytics => self.draw_analytics(ui),
                    Tab::Cleaner => self.draw_cleaner(ui),
                });
                ui.separator();
                ui.label(
                    RichText::new(&self.status_msg)
                        .size(12.0)
                        .color(Color32::LIGHT_GRAY),
                );
            });
        });
    }
}