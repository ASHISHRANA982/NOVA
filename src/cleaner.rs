use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{vec2, Align, Color32, Frame, Layout, RichText, ScrollArea, SidePanel, TextEdit, Ui};
use rayon::prelude::*;

use crate::app::Act;
use crate::config::Config;
use crate::fsops::{self, DriveInfo};
use crate::theme::{self, pal, accent};
use crate::util;
use crate::widgets;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Folders,
    RecycleBin,
}

struct CleanCat {
    name: &'static str,
    desc: &'static str,
    paths: Vec<PathBuf>,
    prefix: Option<&'static str>,
    safe: bool,
    use_trash: bool,
    kind: Kind,
    size: u64,
    files: u64,
    selected: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CTab {
    Junk,
    Dups,
}

pub struct DupGroup {
    size: u64,
    files: Vec<PathBuf>,
}

struct Dups {
    root_text: String,
    min_kb: String,
    job: Option<(Receiver<Vec<DupGroup>>, Arc<AtomicBool>, Arc<AtomicU64>, Instant)>,
    groups: Vec<DupGroup>,
    marked: HashSet<PathBuf>,
    scanned: bool,
    msg: String,
}

pub struct Cleaner {
    cats: Vec<CleanCat>,
    tab: CTab,
    scan_rx: Option<Receiver<Vec<(u64, u64)>>>,
    clean_rx: Option<Receiver<()>>,
    last_scan: Option<Instant>,
    before_total: u64,
    pending_free_calc: bool,
    status: String,
    started: bool,
    dups: Dups,
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

fn build_cats() -> Vec<CleanCat> {
    let local = env_path("LOCALAPPDATA");
    let roaming = env_path("APPDATA");
    let windir = env_path("SystemRoot").unwrap_or_else(|| PathBuf::from("C:\\Windows"));
    let progdata = env_path("ProgramData");
    let j = |b: &Option<PathBuf>, rest: &str| b.as_ref().map(|p| p.join(rest));

    let mut browser: Vec<PathBuf> = Vec::new();
    for base in [
        "Google\\Chrome\\User Data\\Default",
        "Microsoft\\Edge\\User Data\\Default",
        "BraveSoftware\\Brave-Browser\\User Data\\Default",
    ] {
        for sub in ["Cache", "Code Cache", "GPUCache"] {
            if let Some(p) = j(&local, &format!("{base}\\{sub}")) {
                browser.push(p);
            }
        }
    }
    if let Some(profiles) = j(&local, "Mozilla\\Firefox\\Profiles") {
        if let Ok(rd) = fs::read_dir(profiles) {
            for e in rd.flatten() {
                browser.push(e.path().join("cache2"));
            }
        }
    }
    let mut temp = vec![std::env::temp_dir()];
    temp.push(windir.join("Temp"));

    let mut discord = Vec::new();
    for sub in ["Cache", "Code Cache", "GPUCache"] {
        if let Some(p) = j(&roaming, &format!("discord\\{sub}")) {
            discord.push(p);
        }
    }
    let mut wer = Vec::new();
    if let Some(p) = j(&local, "Microsoft\\Windows\\WER") {
        wer.push(p);
    }
    if let Some(p) = j(&progdata, "Microsoft\\Windows\\WER") {
        wer.push(p);
    }

    let mk = |name, desc, paths: Vec<PathBuf>, prefix, safe, use_trash, kind| CleanCat {
        name,
        desc,
        paths,
        prefix,
        safe,
        use_trash,
        kind,
        size: 0,
        files: 0,
        selected: safe,
    };
    vec![
        mk("Browser Cache", "Chrome, Edge, Brave and Firefox cache files", browser, None, true, false, Kind::Folders),
        mk("Temporary Files", "User and Windows temp folders (some need Administrator)", temp, None, true, false, Kind::Folders),
        mk("Discord Cache", "Discord cache, code cache and GPU cache", discord, None, true, false, Kind::Folders),
        mk(
            "Thumbnail Cache",
            "Explorer thumbnail and icon cache files",
            j(&local, "Microsoft\\Windows\\Explorer").into_iter().collect(),
            Some("thumbcache"),
            true,
            false,
            Kind::Folders,
        ),
        mk("Windows Error Reports", "Crash reports and diagnostic data", wer, None, true, false, Kind::Folders),
        mk(
            "Windows Update Cache",
            "Downloaded update files (needs Administrator)",
            vec![windir.join("SoftwareDistribution\\Download")],
            None,
            true,
            false,
            Kind::Folders,
        ),
        mk("Recycle Bin", "Empty the Recycle Bin on all drives", Vec::new(), None, false, false, Kind::RecycleBin),
        mk(
            "Downloads Folder",
            "Everything in Downloads - goes to the Recycle Bin",
            dirs::download_dir().into_iter().collect(),
            None,
            false,
            true,
            Kind::Folders,
        ),
    ]
}

/// Entries that would be removed for a category (top-level entries inside each path).
fn category_entries(c: &CleanCat) -> Vec<PathBuf> {
    let mut v = Vec::new();
    for p in &c.paths {
        if let Ok(rd) = fs::read_dir(p) {
            for e in rd.flatten() {
                if let Some(pre) = c.prefix {
                    let n = e.file_name().to_string_lossy().to_lowercase();
                    if !n.starts_with(pre) && !n.starts_with("iconcache") {
                        continue;
                    }
                }
                v.push(e.path());
            }
        }
    }
    v
}

fn measure(paths: &[PathBuf]) -> (u64, u64) {
    let cancel = AtomicBool::new(false);
    let mut size = 0;
    let mut files = 0;
    for p in paths {
        if p.is_dir() {
            let (s, f) = fsops::dir_size_count(p, &cancel);
            size += s;
            files += f;
        } else if let Ok(m) = fs::metadata(p) {
            size += m.len();
            files += 1;
        }
    }
    (size, files)
}

#[cfg(windows)]
fn empty_recycle_bin() {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", "Clear-RecycleBin -Force -ErrorAction SilentlyContinue"])
        .creation_flags(0x0800_0000)
        .status();
}
#[cfg(not(windows))]
fn empty_recycle_bin() {}

#[cfg(windows)]
fn recycle_bin_roots() -> Vec<PathBuf> {
    ('A'..='Z')
        .map(|c| PathBuf::from(format!("{c}:\\$Recycle.Bin")))
        .filter(|p| p.exists())
        .collect()
}
#[cfg(not(windows))]
fn recycle_bin_roots() -> Vec<PathBuf> {
    Vec::new()
}

fn hash_file(p: &Path, limit: Option<u64>) -> Option<[u8; 32]> {
    let f = fs::File::open(p).ok()?;
    let mut h = blake3::Hasher::new();
    let mut reader: Box<dyn Read> = match limit {
        Some(l) => Box::new(f.take(l)),
        None => Box::new(f),
    };
    std::io::copy(&mut reader, &mut h).ok()?;
    Some(*h.finalize().as_bytes())
}

fn dup_groups_for_size(size: u64, files: &[PathBuf]) -> Vec<DupGroup> {
    let mut out = Vec::new();
    let mut partial: HashMap<[u8; 32], Vec<PathBuf>> = HashMap::new();
    for p in files {
        if let Some(h) = hash_file(p, Some(65536)) {
            partial.entry(h).or_default().push(p.clone());
        }
    }
    for (_, v) in partial {
        if v.len() < 2 {
            continue;
        }
        if size <= 65536 {
            out.push(DupGroup { size, files: v });
            continue;
        }
        let mut full: HashMap<[u8; 32], Vec<PathBuf>> = HashMap::new();
        for p in v {
            if let Some(h) = hash_file(&p, None) {
                full.entry(h).or_default().push(p);
            }
        }
        for (_, g) in full {
            if g.len() > 1 {
                out.push(DupGroup { size, files: g });
            }
        }
    }
    out
}

impl Cleaner {
    pub fn new() -> Self {
        Cleaner {
            cats: build_cats(),
            tab: CTab::Junk,
            scan_rx: None,
            clean_rx: None,
            last_scan: None,
            before_total: 0,
            pending_free_calc: false,
            status: String::new(),
            started: false,
            dups: Dups {
                root_text: dirs::home_dir().map(|p| p.display().to_string()).unwrap_or_default(),
                min_kb: "1024".into(),
                job: None,
                groups: Vec::new(),
                marked: HashSet::new(),
                scanned: false,
                msg: String::new(),
            },
        }
    }

    pub fn is_busy(&self) -> bool {
        self.scan_rx.is_some() || self.clean_rx.is_some() || self.dups.job.is_some()
    }

    fn total(&self) -> u64 {
        self.cats.iter().map(|c| c.size).sum()
    }

    fn start_scan(&mut self, ctx: &egui::Context) {
        let specs: Vec<(Vec<PathBuf>, Option<&'static str>, Kind)> =
            self.cats.iter().map(|c| (c.paths.clone(), c.prefix, c.kind)).collect();
        let (tx, rx) = channel();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let out: Vec<(u64, u64)> = specs
                .par_iter()
                .map(|(paths, prefix, kind)| match kind {
                    Kind::RecycleBin => measure(&recycle_bin_roots()),
                    Kind::Folders => {
                        let tmp = CleanCat {
                            name: "",
                            desc: "",
                            paths: paths.clone(),
                            prefix: *prefix,
                            safe: true,
                            use_trash: false,
                            kind: *kind,
                            size: 0,
                            files: 0,
                            selected: false,
                        };
                        measure(&category_entries(&tmp))
                    }
                })
                .collect();
            let _ = tx.send(out);
            ctx2.request_repaint();
        });
        self.scan_rx = Some(rx);
        self.status = "Scanning...".into();
    }

    fn start_clean(&mut self, ctx: &egui::Context) {
        self.before_total = self.total();
        let jobs: Vec<(Vec<PathBuf>, bool, Kind)> = self
            .cats
            .iter()
            .filter(|c| c.selected)
            .map(|c| (category_entries(c), c.use_trash, c.kind))
            .collect();
        let (tx, rx) = channel();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            for (entries, use_trash, kind) in jobs {
                match kind {
                    Kind::RecycleBin => empty_recycle_bin(),
                    Kind::Folders => {
                        if use_trash {
                            let _ = fsops::trash_paths(&entries);
                        } else {
                            for e in entries {
                                let _ = fsops::delete_permanent(&[e]);
                            }
                        }
                    }
                }
            }
            let _ = tx.send(());
            ctx2.request_repaint();
        });
        self.clean_rx = Some(rx);
        self.status = "Cleaning...".into();
    }

    pub fn poll(&mut self, cfg: &mut Config, ctx: &egui::Context) {
        if let Some(rx) = &self.scan_rx {
            match rx.try_recv() {
                Ok(v) => {
                    for (c, (s, f)) in self.cats.iter_mut().zip(v) {
                        c.size = s;
                        c.files = f;
                    }
                    self.scan_rx = None;
                    self.last_scan = Some(Instant::now());
                    if self.pending_free_calc {
                        self.pending_free_calc = false;
                        let freed = self.before_total.saturating_sub(self.total());
                        cfg.total_cleaned += freed;
                        crate::config::save(cfg);
                        self.status = format!("Freed {}", util::human_size(freed));
                    } else {
                        self.status = "Ready to Clean".into();
                    }
                }
                Err(TryRecvError::Disconnected) => self.scan_rx = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.clean_rx {
            match rx.try_recv() {
                Ok(()) | Err(TryRecvError::Disconnected) => {
                    self.clean_rx = None;
                    self.pending_free_calc = true;
                    self.start_scan(ctx);
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some((rx, _, _, _)) = &self.dups.job {
            match rx.try_recv() {
                Ok(g) => {
                    self.dups.groups = g;
                    self.dups.job = None;
                    self.dups.scanned = true;
                    self.dups.marked.clear();
                }
                Err(TryRecvError::Disconnected) => self.dups.job = None,
                Err(TryRecvError::Empty) => {}
            }
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, ctx: &egui::Context, drives: &[DriveInfo], cfg: &mut Config) -> Vec<Act> {
        let mut acts = Vec::new();
        if !self.started {
            self.started = true;
            self.start_scan(ctx);
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new("Smart Cleaner").size(24.0).strong());
            ui.add_space(16.0);
            if widgets::chip(ui, "🧹 Junk Cleaner", self.tab == CTab::Junk).clicked() {
                self.tab = CTab::Junk;
            }
            if widgets::chip(ui, "📑 Duplicate Finder", self.tab == CTab::Dups).clicked() {
                self.tab = CTab::Dups;
            }
        });
        ui.add_space(8.0);
        if self.is_busy() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        match self.tab {
            CTab::Junk => self.junk_ui(ui, ctx, drives, cfg),
            CTab::Dups => self.dups_ui(ui, ctx, &mut acts),
        }
        acts
    }

    fn junk_ui(&mut self, ui: &mut Ui, ctx: &egui::Context, drives: &[DriveInfo], cfg: &Config) {
        let dark = ui.visuals().dark_mode;
        let p = pal(dark);
        let busy = self.scan_rx.is_some() || self.clean_rx.is_some();

        // stat cards
        let w = ((ui.available_width() - 3.0 * ui.spacing().item_spacing.x) / 4.0).max(160.0);
        let status = if self.clean_rx.is_some() {
            "Cleaning..."
        } else if self.scan_rx.is_some() {
            "Scanning..."
        } else if self.status.is_empty() {
            "Ready to Clean"
        } else {
            &self.status
        };
        let last = match self.last_scan {
            Some(t) if t.elapsed() < Duration::from_secs(5) => "Just now".to_string(),
            Some(t) => format!("{} min ago", t.elapsed().as_secs() / 60),
            None => "Never".to_string(),
        };
        ui.horizontal(|ui| {
            widgets::stat_card(ui, w, "🗂", "Total Scannable", &util::human_size(self.total()), "Estimated size", theme::BLUE);
            widgets::stat_card(ui, w, "🕒", "Last Scan", &last, "", accent());
            widgets::stat_card(ui, w, "🗑", "Total Cleaned", &util::human_size(cfg.total_cleaned), "All-time freed", theme::ORANGE);
            widgets::stat_card(ui, w, "✔", "Current Status", status, "", theme::PURPLE);
        });
        ui.add_space(10.0);

        SidePanel::right("cl_right")
            .exact_width(310.0)
            .resizable(false)
            .frame(Frame::none())
            .show_inside(ui, |ui| {
                theme::card_frame(dark).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new("Drive Usage").strong().size(16.0));
                    ui.add_space(4.0);
                    for d in drives.iter().take(4) {
                        ui.label(RichText::new(format!("{}  {}", d.short(), d.fs)).size(12.5));
                        ui.add(egui::ProgressBar::new(d.pct()).desired_height(7.0).fill(theme::usage_color(d.pct())));
                        ui.label(
                            RichText::new(format!(
                                "Used {}  ·  Free {}  ·  {:.0}% used",
                                util::human_size(d.used()),
                                util::human_size(d.free),
                                d.pct() * 100.0
                            ))
                            .size(11.5)
                            .color(p.dim),
                        );
                        ui.add_space(4.0);
                    }
                });
                ui.add_space(8.0);
                theme::card_frame(dark).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new("Quick Actions").strong().size(16.0));
                    ui.add_space(4.0);
                    if ui.add_sized([ui.available_width(), 34.0], egui::Button::new(RichText::new("🔍 Scan for Junk Files").color(Color32::WHITE).strong()).fill(theme::BLUE)).clicked() && !busy {
                        self.start_scan(ctx);
                    }
                    let sel: u64 = self.cats.iter().filter(|c| c.selected).map(|c| c.size).sum();
                    if ui
                        .add_enabled(
                            !busy && sel > 0,
                            egui::Button::new(format!("🗑 Clean Selected Files ({})", util::human_size(sel))).min_size(vec2(ui.available_width(), 34.0)),
                        )
                        .clicked()
                    {
                        self.start_clean(ctx);
                    }
                    ui.add_space(4.0);
                    ui.label(RichText::new("Tip: run Ashish Explorer as Administrator to clean Windows system folders.").size(11.5).color(p.dim));
                });
                ui.add_space(8.0);
                theme::card_frame(dark).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new("📑 Duplicate File Finder").strong().size(16.0));
                    ui.label(RichText::new("Find and remove duplicate files to free up more space.").size(12.0).color(p.dim));
                    ui.add_space(4.0);
                    if widgets::primary_button(ui, "Go to Duplicate Finder  ›", true).clicked() {
                        self.tab = CTab::Dups;
                    }
                });
            });

        theme::card_frame(dark).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("Cleanup Categories").strong().size(16.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button("Select none").clicked() {
                        for c in &mut self.cats {
                            c.selected = false;
                        }
                    }
                    if ui.small_button("Select safe").clicked() {
                        for c in &mut self.cats {
                            c.selected = c.safe;
                        }
                    }
                });
            });
            ui.add_space(4.0);
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                for c in &mut self.cats {
                    let fill = if c.selected { accent().linear_multiply(0.08) } else { p.bg.linear_multiply(0.5) };
                    Frame::none().fill(fill).rounding(egui::Rounding::same(10.0)).inner_margin(egui::Margin::symmetric(12.0, 8.0)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut c.selected, "");
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(c.name).strong().size(14.5));
                                    let (t, col) = if c.safe { ("Safe", accent()) } else { ("Caution", theme::RED) };
                                    ui.label(RichText::new(t).size(11.0).color(col));
                                });
                                ui.label(RichText::new(c.desc).size(12.0).color(p.dim));
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(RichText::new(util::human_size(c.size)).size(15.0).strong().color(theme::BLUE));
                                ui.label(RichText::new(format!("{} files", c.files)).size(11.5).color(p.dim));
                            });
                        });
                    });
                    ui.add_space(2.0);
                }
            });
        });
    }

    fn dups_ui(&mut self, ui: &mut Ui, ctx: &egui::Context, acts: &mut Vec<Act>) {
        let dark = ui.visuals().dark_mode;
        let p = pal(dark);
        let _ = acts;
        theme::card_frame(dark).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label("Folder:");
                ui.add(TextEdit::singleline(&mut self.dups.root_text).desired_width(380.0));
                ui.label("Min size (KB):");
                ui.add(TextEdit::singleline(&mut self.dups.min_kb).desired_width(70.0));
                let running = self.dups.job.is_some();
                if widgets::primary_button(ui, "Find duplicates", !running).clicked() {
                    let root = PathBuf::from(self.dups.root_text.trim());
                    if root.is_dir() {
                        let min = self.dups.min_kb.trim().parse::<u64>().unwrap_or(1024) * 1024;
                        self.start_dups(root, min, ctx);
                    } else {
                        self.dups.msg = "That folder does not exist.".into();
                    }
                }
                if let Some((_, cancel, _, _)) = &self.dups.job {
                    if ui.button("Cancel").clicked() {
                        cancel.store(true, Relaxed);
                    }
                }
            });
            if let Some((_, _, n, t)) = &self.dups.job {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new(format!("Scanning... {} files checked ({:.0}s)", n.load(Relaxed), t.elapsed().as_secs_f32()))
                            .color(theme::ORANGE),
                    );
                });
            }
            if !self.dups.msg.is_empty() {
                ui.label(RichText::new(&self.dups.msg).color(p.dim));
            }
        });
        ui.add_space(8.0);

        if self.dups.scanned {
            let wasted: u64 = self.dups.groups.iter().map(|g| g.size * (g.files.len() as u64 - 1)).sum();
            let marked_size: u64 = self
                .dups
                .groups
                .iter()
                .map(|g| g.files.iter().filter(|f| self.dups.marked.contains(*f)).count() as u64 * g.size)
                .sum();
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{} duplicate groups · {} wasted",
                        self.dups.groups.len(),
                        util::human_size(wasted)
                    ))
                    .strong(),
                );
                if ui.button("Auto-select (keep one per group)").clicked() {
                    self.dups.marked.clear();
                    for g in &self.dups.groups {
                        let keep = g.files.iter().min_by_key(|f| f.as_os_str().len()).cloned();
                        for f in &g.files {
                            if Some(f) != keep.as_ref() {
                                self.dups.marked.insert(f.clone());
                            }
                        }
                    }
                }
                if ui.button("Clear selection").clicked() {
                    self.dups.marked.clear();
                }
                let n = self.dups.marked.len();
                if ui
                    .add_enabled(
                        n > 0,
                        egui::Button::new(RichText::new(format!("🗑 Move {} files to Recycle Bin ({})", n, util::human_size(marked_size))).color(Color32::WHITE))
                            .fill(theme::RED),
                    )
                    .clicked()
                {
                    let paths: Vec<PathBuf> = self.dups.marked.iter().cloned().collect();
                    match fsops::trash_paths(&paths) {
                        Ok(()) => self.dups.msg = format!("Moved {} files to the Recycle Bin.", paths.len()),
                        Err(e) => self.dups.msg = format!("Error: {e}"),
                    }
                    for g in &mut self.dups.groups {
                        g.files.retain(|f| !self.dups.marked.contains(f) || f.exists());
                    }
                    self.dups.groups.retain(|g| g.files.len() > 1);
                    self.dups.marked.clear();
                }
            });
            ui.add_space(4.0);
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                for (gi, g) in self.dups.groups.iter().enumerate() {
                    theme::card_frame(dark).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(format!("{} copies · {} each", g.files.len(), util::human_size(g.size))).strong());
                        for f in &g.files {
                            let mut on = self.dups.marked.contains(f);
                            ui.horizontal(|ui| {
                                if ui.checkbox(&mut on, "").changed() {
                                    if on {
                                        self.dups.marked.insert(f.clone());
                                    } else {
                                        self.dups.marked.remove(f);
                                    }
                                }
                                ui.label(RichText::new(util::truncate_middle(&f.display().to_string(), 110)).size(12.5));
                                if ui.small_button("📂").on_hover_text("Show in File Explorer").clicked() {
                                    fsops::reveal(f);
                                }
                            });
                        }
                    });
                    ui.add_space(3.0);
                    let _ = gi;
                }
            });
        }
    }

    fn start_dups(&mut self, root: PathBuf, min: u64, ctx: &egui::Context) {
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let count = Arc::new(AtomicU64::new(0));
        let (c2, n2, ctx2) = (cancel.clone(), count.clone(), ctx.clone());
        std::thread::spawn(move || {
            let by_size: Mutex<HashMap<u64, Vec<PathBuf>>> = Mutex::new(HashMap::new());
            fsops::par_walk(&root, &c2, &|dir, chunk| {
                n2.fetch_add(chunk.len() as u64, Relaxed);
                let mut m = by_size.lock().unwrap();
                for w in chunk {
                    if !w.is_dir && w.size >= min.max(1) {
                        m.entry(w.size).or_default().push(dir.join(&w.name));
                    }
                }
            });
            let cands: Vec<(u64, Vec<PathBuf>)> =
                by_size.into_inner().unwrap().into_iter().filter(|(_, v)| v.len() > 1).collect();
            let mut groups: Vec<DupGroup> = if c2.load(Relaxed) {
                Vec::new()
            } else {
                cands.par_iter().flat_map_iter(|(s, f)| dup_groups_for_size(*s, f)).collect()
            };
            groups.sort_by(|a, b| {
                (b.size * b.files.len() as u64).cmp(&(a.size * a.files.len() as u64))
            });
            let _ = tx.send(groups);
            ctx2.request_repaint();
        });
        self.dups.job = Some((rx, cancel, count, Instant::now()));
        self.dups.msg.clear();
        self.dups.scanned = false;
    }
}
