use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{
    vec2, Align, Align2, Button, Context, Event, Frame, Id, Key, Layout, Margin, Order, RichText,
    Rounding, ScrollArea, TextEdit, Window,
};

use crate::analytics::Analytics;
use crate::cleaner::Cleaner;
use crate::config::{self, Config};
use crate::explorer::{Explorer, UiCtx};
use crate::fsops::{self, DriveInfo, Job, Props, Term};
use crate::protect::{self, Assessed, Level};
use crate::search::Search;
use crate::theme::{self, pal, ACCENT};
use crate::updater::{self, Updater};
use crate::util;
use crate::widgets;
use crate::zipops;

pub enum Act {
    Navigate(PathBuf),
    Open(PathBuf),
    Reveal(PathBuf),
    Copy(Vec<PathBuf>),
    Cut(Vec<PathBuf>),
    Paste,
    PasteInto(PathBuf),
    Rename(PathBuf),
    Delete { paths: Vec<PathBuf>, permanent: bool },
    NewFolder,
    NewFile,
    Props(PathBuf),
    CopyPath(Vec<PathBuf>),
    Pin(PathBuf),
    Terminal(PathBuf, Term),
    Analyze(PathBuf),
    Refresh,
    SaveConfig,
    NewTab(PathBuf),
    NewWindow(PathBuf),
    OpenWith { path: PathBuf, app: Option<PathBuf> },
    Compress(Vec<PathBuf>),
    Extract { zip: PathBuf, here: bool },
    Transfer { paths: Vec<PathBuf>, dest: PathBuf, copy: bool },
    Duplicate(Vec<PathBuf>),
    Protect(PathBuf, bool),
    NewVault,
    Undo,
    OpenDevices,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Explorer,
    Search,
    Library,
    Analytics,
    Cleaner,
    Vault,
    Protection,
    Settings,
}

pub enum Dialog {
    Rename { path: PathBuf, text: String },
    NewFolder { text: String },
    NewFile { text: String },
    ConfirmDelete { paths: Vec<PathBuf>, reason: Option<String> },
    Properties(Props),
    Message(String),
    Permission { action: String, items: Vec<Assessed>, ack: bool, act: Option<Act> },
}

enum UndoOp {
    Rename { from: PathBuf, to: PathBuf },
    Moved(Vec<(PathBuf, PathBuf)>),
    Copied(Vec<PathBuf>),
    Created(PathBuf),
    Trashed(Vec<PathBuf>),
}

pub struct AshishApp {
    pub(crate) cfg: Config,
    pub(crate) tab: Tab,
    pub(crate) ex: Explorer,
    tabs: Vec<Option<Explorer>>,
    cur: usize,
    search: Search,
    lib: Search,
    an: Analytics,
    cl: Cleaner,
    clip: Vec<PathBuf>,
    clip_cut: bool,
    dialog: Option<Dialog>,
    jobs: Vec<Job>,
    toast: Option<(String, Instant)>,
    pub(crate) drives: Vec<DriveInfo>,
    drives_at: Instant,
    applied: (bool, f32),
    pub(crate) upd: Updater,
    apps: Vec<(String, PathBuf)>,
    devices: Arc<Mutex<Vec<String>>>,
    devices_at: Option<Instant>,
    undo: Vec<UndoOp>,
    bypass: bool,
    collapsed: bool,
    pub(crate) vault_unlocked: bool,
    pub(crate) vault_pw: String,
    pub(crate) vault_pw2: String,
    pub(crate) vault_old: String,
    pub(crate) vault_name: String,
    pub(crate) vault_msg: String,
    pub(crate) vault_target: Option<PathBuf>,
    pub(crate) protect_input: String,
}

impl AshishApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let cfg = config::load();
        theme::apply(&cc.egui_ctx, cfg.dark);
        cc.egui_ctx.set_zoom_factor(cfg.zoom.clamp(0.7, 2.0));
        let arg = std::env::args().nth(1).map(PathBuf::from).filter(|p| p.is_dir());
        let start = arg.unwrap_or_else(|| {
            if cfg.default_drive.is_some() {
                PathBuf::new()
            } else {
                dirs::home_dir().unwrap_or_default()
            }
        });
        let applied = (cfg.dark, cfg.zoom);
        AshishApp {
            ex: Explorer::new(start, cfg.show_hidden),
            tabs: vec![None],
            cur: 0,
            cfg,
            tab: Tab::Explorer,
            search: Search::new(false),
            lib: Search::new(true),
            an: Analytics::new(),
            cl: Cleaner::new(),
            clip: Vec::new(),
            clip_cut: false,
            dialog: None,
            jobs: Vec::new(),
            toast: None,
            drives: fsops::drives(),
            drives_at: Instant::now(),
            applied,
            upd: Updater::new(),
            apps: fsops::open_with_apps(),
            devices: Arc::new(Mutex::new(Vec::new())),
            devices_at: None,
            undo: Vec::new(),
            bypass: false,
            collapsed: false,
            vault_unlocked: false,
            vault_pw: String::new(),
            vault_pw2: String::new(),
            vault_old: String::new(),
            vault_name: "Private".into(),
            vault_msg: String::new(),
            vault_target: None,
            protect_input: String::new(),
        }
    }

    pub(crate) fn toast(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), Instant::now()));
    }

    // ------------------------------------------------------------ tabs
    fn switch_tab(&mut self, i: usize) {
        if i == self.cur || i >= self.tabs.len() {
            return;
        }
        if let Some(e) = self.tabs[i].take() {
            let old = std::mem::replace(&mut self.ex, e);
            self.tabs[self.cur] = Some(old);
            self.cur = i;
        }
    }

    fn new_tab(&mut self, path: PathBuf) {
        let e = Explorer::new(path, self.cfg.show_hidden);
        let old = std::mem::replace(&mut self.ex, e);
        self.tabs[self.cur] = Some(old);
        self.tabs.push(None);
        self.cur = self.tabs.len() - 1;
        self.tab = Tab::Explorer;
    }

    fn close_tab(&mut self, i: usize) {
        if self.tabs.len() <= 1 {
            return;
        }
        if i == self.cur {
            self.tabs.remove(i);
            let nc = i.min(self.tabs.len() - 1);
            if let Some(e) = self.tabs[nc].take() {
                self.ex = e;
            }
            self.cur = nc;
        } else {
            self.tabs.remove(i);
            if i < self.cur {
                self.cur -= 1;
            }
        }
    }

    fn tab_bar(&mut self, ui: &mut egui::Ui) {
        let p = pal(self.cfg.dark);
        let n = self.tabs.len();
        let (mut sw, mut cl, mut add) = (None, None, false);
        ui.horizontal(|ui| {
            for i in 0..n {
                let title = if i == self.cur {
                    self.ex.title()
                } else {
                    self.tabs[i].as_ref().map(|e| e.title()).unwrap_or_default()
                };
                let active = i == self.cur;
                Frame::none()
                    .fill(if active { p.card_hi } else { p.card })
                    .rounding(Rounding::same(10.0))
                    .inner_margin(Margin::symmetric(10.0, 3.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let mut t = RichText::new(format!("📁 {}", util::truncate_middle(&title, 20)));
                            if active {
                                t = t.strong();
                            }
                            if ui.add(Button::new(t).frame(false)).clicked() {
                                sw = Some(i);
                            }
                            if n > 1 && ui.add(Button::new("✕").frame(false).small()).on_hover_text("Close tab (Ctrl+W)").clicked() {
                                cl = Some(i);
                            }
                        });
                    });
            }
            if ui.button("➕").on_hover_text("New tab (Ctrl+T)").clicked() {
                add = true;
            }
        });
        if let Some(i) = sw {
            self.switch_tab(i);
        }
        if let Some(i) = cl {
            self.close_tab(i);
        }
        if add {
            let p = self.ex.cwd.clone();
            self.new_tab(p);
        }
    }

    // ------------------------------------------------------------ polling
    fn poll(&mut self, ctx: &Context) {
        if self.drives_at.elapsed() > Duration::from_secs(5) {
            self.drives = fsops::drives();
            self.drives_at = Instant::now();
        }
        if self.devices_at.map(|t| t.elapsed() > Duration::from_secs(15)).unwrap_or(true) {
            self.devices_at = Some(Instant::now());
            let dv = self.devices.clone();
            let c = ctx.clone();
            std::thread::spawn(move || {
                *dv.lock().unwrap() = fsops::portable_devices();
                c.request_repaint();
            });
        }
        self.search.poll();
        self.lib.poll();
        self.an.poll();
        self.cl.poll(&mut self.cfg, ctx);

        let finished: Vec<usize> = self.jobs.iter().enumerate().filter(|(_, j)| j.finished.load(Relaxed)).map(|(i, _)| i).collect();
        for i in finished.into_iter().rev() {
            let j = self.jobs.remove(i);
            let moves = j.moves.lock().unwrap().clone();
            if !moves.is_empty() {
                if j.cut {
                    self.undo.push(UndoOp::Moved(moves));
                } else {
                    self.undo.push(UndoOp::Copied(moves.into_iter().map(|m| m.1).collect()));
                }
            }
            let err = j.error.lock().unwrap().take();
            match err {
                Some(e) => self.dialog = Some(Dialog::Message(e)),
                None => self.toast("Done"),
            }
            self.ex.refresh();
        }
        if !self.jobs.is_empty() || self.search.is_busy() || self.lib.is_busy() || self.an.is_busy() || self.cl.is_busy() {
            ctx.request_repaint_after(Duration::from_millis(150));
        }
    }

    // ------------------------------------------------------------ shortcuts
    fn shortcuts(&mut self, ctx: &Context) -> Vec<Act> {
        let mut acts = Vec::new();
        if ctx.wants_keyboard_input() {
            return acts;
        }
        let (cmd, shift, alt) = ctx.input(|i| (i.modifiers.command, i.modifiers.shift, i.modifiers.alt));
        let key = |k: Key| ctx.input(|i| i.key_pressed(k));
        let ev = |f: fn(&Event) -> bool| ctx.input(|i| i.events.iter().any(f));

        if cmd && (key(Key::F) || key(Key::E)) {
            self.tab = Tab::Search;
            self.search.focus = true;
        }
        if cmd && key(Key::T) {
            let p = self.ex.cwd.clone();
            self.new_tab(p);
        }
        if cmd && key(Key::W) {
            let c = self.cur;
            self.close_tab(c);
        }
        if cmd && key(Key::N) && !shift {
            let p = self.ex.cwd.clone();
            fsops::new_window(&p);
        }
        if cmd && key(Key::Tab) && self.tabs.len() > 1 {
            let n = (self.cur + 1) % self.tabs.len();
            self.switch_tab(n);
        }
        if key(Key::F5) {
            acts.push(Act::Refresh);
        }
        if cmd && key(Key::Z) {
            acts.push(Act::Undo);
        }
        if self.tab != Tab::Explorer {
            return acts;
        }
        let sel = self.ex.selected_paths();
        if ((cmd && key(Key::C)) || ev(|e| matches!(e, Event::Copy))) && !sel.is_empty() {
            acts.push(Act::Copy(sel.clone()));
        }
        if ((cmd && key(Key::X)) || ev(|e| matches!(e, Event::Cut))) && !sel.is_empty() {
            acts.push(Act::Cut(sel.clone()));
        }
        if (cmd && key(Key::V)) || ev(|e| matches!(e, Event::Paste(_))) {
            acts.push(Act::Paste);
        }
        if cmd && key(Key::A) {
            self.ex.select_all();
        }
        if cmd && key(Key::I) {
            self.ex.invert_selection();
        }
        if cmd && key(Key::L) {
            self.ex.start_editing_address();
        }
        if cmd && shift && key(Key::N) {
            acts.push(Act::NewFolder);
        }
        if cmd && key(Key::D) && !sel.is_empty() {
            acts.push(Act::Delete { paths: sel.clone(), permanent: false });
        }
        if key(Key::Delete) && !sel.is_empty() {
            acts.push(Act::Delete { paths: sel.clone(), permanent: shift });
        }
        if key(Key::F2) && sel.len() == 1 {
            acts.push(Act::Rename(sel[0].clone()));
        }
        if alt && key(Key::Enter) && sel.len() == 1 {
            acts.push(Act::Props(sel[0].clone()));
        } else if key(Key::Enter) && sel.len() == 1 {
            acts.push(Act::Open(sel[0].clone()));
        }
        if key(Key::Escape) {
            self.ex.select_none();
        }
        if key(Key::Space) {
            self.cfg.show_preview = !self.cfg.show_preview;
        }
        if alt && key(Key::ArrowLeft) {
            self.ex.back();
        }
        if alt && key(Key::ArrowRight) {
            self.ex.forward();
        }
        if (alt && key(Key::ArrowUp)) || key(Key::Backspace) {
            self.ex.up();
        }
        if !alt && key(Key::ArrowRight) {
            self.ex.expand_selected(true);
        }
        if !alt && key(Key::ArrowLeft) {
            self.ex.expand_selected(false);
        }
        if !alt && key(Key::ArrowDown) {
            self.ex.key_nav(true, shift);
        }
        if !alt && key(Key::ArrowUp) {
            self.ex.key_nav(false, shift);
        }
        if key(Key::Home) {
            self.ex.key_edge(false);
        }
        if key(Key::End) {
            self.ex.key_edge(true);
        }
        acts
    }

    // ------------------------------------------------------------ actions
    fn in_locked_vault(&self, p: &std::path::Path) -> bool {
        !self.vault_unlocked && self.cfg.vaults.iter().any(|v| p.starts_with(v))
    }

    /// Returns Some(act) when it may proceed; otherwise opens the permission dialog.
    fn guard(&mut self, action: &str, paths: &[PathBuf], act: Act) -> Option<Act> {
        if self.bypass {
            return Some(act);
        }
        let items = protect::assess_all(paths, &self.cfg);
        if items.is_empty() {
            return Some(act);
        }
        self.dialog = Some(Dialog::Permission { action: action.to_string(), items, ack: false, act: Some(act) });
        None
    }

    fn apply(&mut self, ctx: &Context, act: Act) {
        match act {
            Act::Navigate(p) => {
                if self.in_locked_vault(&p) {
                    self.tab = Tab::Vault;
                    self.toast("Unlock the vault first");
                    return;
                }
                self.tab = Tab::Explorer;
                self.ex.navigate(p);
            }
            Act::Open(p) => {
                if self.in_locked_vault(&p) {
                    self.tab = Tab::Vault;
                    return;
                }
                if p.is_dir() {
                    self.tab = Tab::Explorer;
                    self.ex.navigate(p);
                } else {
                    fsops::open_path(&p);
                }
            }
            Act::Reveal(p) => fsops::reveal(&p),
            Act::Copy(v) => {
                let n = v.len();
                self.clip = v;
                self.clip_cut = false;
                self.toast(format!("Copied {} item(s)", n));
            }
            Act::Cut(v) => {
                let n = v.len();
                self.clip = v;
                self.clip_cut = true;
                self.toast(format!("Cut {} item(s)", n));
            }
            Act::Paste => {
                if !self.ex.is_home() {
                    let d = self.ex.cwd.clone();
                    self.apply(ctx, Act::PasteInto(d));
                }
            }
            Act::PasteInto(d) => {
                if self.clip.is_empty() {
                    return;
                }
                let paths = self.clip.clone();
                let a = Act::PasteInto(d.clone());
                if self.clip_cut {
                    if self.guard("Move", &paths, a).is_none() {
                        return;
                    }
                }
                let job = fsops::spawn_paste(paths, d, self.clip_cut);
                self.jobs.push(job);
                if self.clip_cut {
                    self.clip.clear();
                }
            }
            Act::Transfer { paths, dest, copy } => {
                if !copy {
                    let a = Act::Transfer { paths: paths.clone(), dest: dest.clone(), copy };
                    if self.guard("Move", &paths, a).is_none() {
                        return;
                    }
                }
                self.jobs.push(fsops::spawn_paste(paths, dest, !copy));
            }
            Act::Duplicate(paths) => {
                if let Some(parent) = paths.first().and_then(|p| p.parent()) {
                    let d = parent.to_path_buf();
                    self.jobs.push(fsops::spawn_paste(paths, d, false));
                }
            }
            Act::Rename(p) => {
                let a = Act::Rename(p.clone());
                if self.guard("Rename", &[p.clone()], a).is_none() {
                    return;
                }
                let text = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.dialog = Some(Dialog::Rename { path: p, text });
            }
            Act::Delete { paths, permanent } => {
                if paths.is_empty() {
                    return;
                }
                let a = Act::Delete { paths: paths.clone(), permanent };
                if self.guard(if permanent { "Permanently delete" } else { "Delete" }, &paths, a).is_none() {
                    return;
                }
                if permanent {
                    self.dialog = Some(Dialog::ConfirmDelete { paths, reason: None });
                } else {
                    match fsops::trash_paths(&paths) {
                        Ok(()) => {
                            self.toast(format!("Moved {} item(s) to the Recycle Bin", paths.len()));
                            self.undo.push(UndoOp::Trashed(paths));
                        }
                        Err(e) => {
                            // e.g. external drives / phones / very large files have no Recycle Bin
                            self.dialog = Some(Dialog::ConfirmDelete { paths, reason: Some(e) });
                        }
                    }
                    self.ex.refresh();
                }
            }
            Act::NewFolder => {
                if !self.ex.is_home() {
                    self.dialog = Some(Dialog::NewFolder { text: "New folder".into() });
                }
            }
            Act::NewFile => {
                if !self.ex.is_home() {
                    self.dialog = Some(Dialog::NewFile { text: "New Text Document.txt".into() });
                }
            }
            Act::Props(p) => self.dialog = Some(Dialog::Properties(fsops::props_for(&p))),
            Act::CopyPath(v) => {
                let s = v.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n");
                ctx.copy_text(s);
                self.toast("Path copied to clipboard");
            }
            Act::Pin(p) => {
                if !self.cfg.favorites.contains(&p) {
                    self.cfg.favorites.push(p);
                    config::save(&self.cfg);
                    self.toast("Pinned to favorites");
                }
            }
            Act::Terminal(d, t) => fsops::open_terminal(&d, t),
            Act::Analyze(p) => {
                self.tab = Tab::Analytics;
                self.an.scan(p, ctx);
            }
            Act::Refresh => self.ex.refresh(),
            Act::SaveConfig => config::save(&self.cfg),
            Act::NewTab(p) => self.new_tab(p),
            Act::NewWindow(p) => fsops::new_window(&p),
            Act::OpenWith { path, app } => match app {
                Some(a) => fsops::open_with(&path, &a),
                None => fsops::open_with_chooser(&path),
            },
            Act::Compress(paths) => {
                if let Some(first) = paths.first() {
                    let dir = first.parent().map(|p| p.to_path_buf()).unwrap_or_default();
                    let stem = if paths.len() == 1 {
                        first.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Archive".into())
                    } else {
                        "Archive".into()
                    };
                    let dest = zipops::unique_zip(&dir, &stem);
                    self.jobs.push(zipops::spawn_zip(paths, dest));
                }
            }
            Act::Extract { zip, here } => {
                let dir = zip.parent().map(|p| p.to_path_buf()).unwrap_or_default();
                let dest = if here {
                    dir
                } else {
                    let stem = zip.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Extracted".into());
                    zipops::unique_dir(&dir, &stem)
                };
                self.jobs.push(zipops::spawn_unzip(zip, dest));
            }
            Act::Protect(p, on) => {
                if on {
                    if !self.cfg.protected.contains(&p) {
                        self.cfg.protected.push(p);
                    }
                    self.toast("Marked as sensitive - actions on it will ask for permission");
                } else {
                    self.cfg.protected.retain(|x| *x != p);
                }
                config::save(&self.cfg);
            }
            Act::NewVault => {
                self.vault_target = Some(self.ex.cwd.clone());
                self.tab = Tab::Vault;
            }
            Act::Undo => self.do_undo(),
            Act::OpenDevices => fsops::open_this_pc_in_windows(),
        }
    }

    fn do_undo(&mut self) {
        let Some(op) = self.undo.pop() else {
            self.toast("Nothing to undo");
            return;
        };
        let r: Result<(), String> = match op {
            UndoOp::Rename { from, to } => std::fs::rename(&to, &from).map_err(|e| e.to_string()),
            UndoOp::Moved(pairs) => {
                let mut err = None;
                for (orig, now) in pairs {
                    if let Err(e) = std::fs::rename(&now, &orig) {
                        err = Some(e.to_string());
                    }
                }
                err.map_or(Ok(()), Err)
            }
            UndoOp::Copied(v) => fsops::trash_paths(&v),
            UndoOp::Created(p) => fsops::trash_paths(&[p]),
            UndoOp::Trashed(v) => fsops::restore_from_trash(&v),
        };
        match r {
            Ok(()) => self.toast("Undone"),
            Err(e) => self.dialog = Some(Dialog::Message(format!("Could not undo: {e}"))),
        }
        self.ex.refresh();
    }

    // ------------------------------------------------------------ sidebar
    fn sidebar(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>, collapsed: bool) {
        let p = pal(self.cfg.dark);
        ui.horizontal(|ui| {
            ui.add(egui::Image::new(egui::include_image!("../assets/logo.png")).fit_to_exact_size(vec2(40.0, 40.0)).rounding(Rounding::same(10.0)));
            if !collapsed {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(RichText::new("Ashish").strong().size(18.0));
                    ui.label(RichText::new("EXPLORER").size(12.0).color(ACCENT).strong());
                });
            }
        });
        ui.add_space(8.0);
        for (tab, icon, label) in [
            (Tab::Explorer, "📁", "Explorer"),
            (Tab::Search, "🔍", "Smart Search"),
            (Tab::Library, "🖼", "Library"),
            (Tab::Analytics, "📊", "Analytics"),
            (Tab::Cleaner, "🧹", "Cleaner"),
            (Tab::Vault, "🔒", "Private Vault"),
            (Tab::Protection, "🛡", "Protection"),
            (Tab::Settings, "⚙", "Settings"),
        ] {
            if widgets::nav_button(ui, icon, label, self.tab == tab, collapsed).clicked() {
                self.tab = tab;
                if tab == Tab::Search {
                    self.search.focus = true;
                }
                if tab == Tab::Library {
                    self.lib.focus = false;
                }
            }
        }
        if collapsed {
            return;
        }
        ui.add_space(4.0);
        ui.separator();
        let released = ui.input(|i| i.pointer.any_released());
        let ptr = ui.input(|i| i.pointer.hover_pos());
        let ctrl = ui.input(|i| i.modifiers.command);
        let drag = self.ex.drag.clone();
        let mut place = |ui: &mut egui::Ui, acts: &mut Vec<Act>, icon: &str, name: &str, path: PathBuf, active: bool| {
            let r = widgets::place_item(ui, icon, name, active);
            if r.clicked() {
                acts.push(Act::Navigate(path.clone()));
            }
            if let (Some(d), Some(pp)) = (&drag, ptr) {
                if released && r.rect.contains(pp) {
                    acts.push(Act::Transfer { paths: d.clone(), dest: path, copy: ctrl });
                }
            }
            r
        };
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            widgets::small_title(ui, "Quick access");
            if widgets::place_item(ui, "🖥", "This PC", self.tab == Tab::Explorer && self.ex.is_home()).clicked() {
                acts.push(Act::Navigate(PathBuf::new()));
            }
            for (icon, name, path) in fsops::quick_places(&self.cfg.default_drive) {
                let active = self.tab == Tab::Explorer && self.ex.cwd == path;
                place(ui, acts, icon, name, path, active);
            }
            if !self.cfg.favorites.is_empty() {
                widgets::small_title(ui, "Favorites");
                let mut remove: Option<usize> = None;
                for (i, f) in self.cfg.favorites.iter().enumerate() {
                    let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| f.display().to_string());
                    let r = place(ui, acts, "⭐", &name, f.clone(), self.tab == Tab::Explorer && self.ex.cwd == *f);
                    r.context_menu(|ui| {
                        if ui.button("Remove from favorites").clicked() {
                            remove = Some(i);
                            ui.close_menu();
                        }
                    });
                }
                if let Some(i) = remove {
                    self.cfg.favorites.remove(i);
                    config::save(&self.cfg);
                }
            }
            widgets::small_title(ui, "Drives");
            for d in &self.drives {
                let active = self.tab == Tab::Explorer && self.ex.cwd == d.mount;
                place(ui, acts, "💾", &d.display(), d.mount.clone(), active);
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), egui::Sense::hover());
                let bar = egui::Rect::from_min_size(rect.min + vec2(10.0, 0.0), vec2(rect.width() - 20.0, 4.0));
                ui.painter().rect_filled(bar, 2.0, p.border);
                ui.painter().rect_filled(egui::Rect::from_min_size(bar.min, vec2(bar.width() * d.pct(), bar.height())), 2.0, theme::usage_color(d.pct()));
            }
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui, ctx: &Context) {
        let p = pal(self.cfg.dark);
        if let Some((_, t)) = &self.toast {
            if t.elapsed() > Duration::from_secs(4) {
                self.toast = None;
            }
        }
        ui.horizontal_centered(|ui| {
            if ui.add(Button::new(if self.cfg.dark { "☀ Light" } else { "🌙 Dark" }).frame(false)).clicked() {
                self.cfg.dark = !self.cfg.dark;
                config::save(&self.cfg);
            }
            ui.separator();
            match &self.toast {
                Some((s, _)) => {
                    ui.label(RichText::new(s).color(ACCENT));
                }
                None => {
                    if !self.clip.is_empty() {
                        ui.label(RichText::new(format!("{} item(s) on clipboard ({})", self.clip.len(), if self.clip_cut { "cut" } else { "copy" })).color(p.dim));
                    } else {
                        ui.label(RichText::new(format!("Ashish Explorer v{}", updater::CURRENT)).color(p.dim));
                    }
                }
            }
            ui.separator();
            let st = self.upd.state.lock().unwrap().clone();
            match st {
                updater::State::Available { version, url } => {
                    let b = Button::new(RichText::new(format!("⬆ Update v{version} available - click to install")).color(egui::Color32::WHITE).strong()).fill(ACCENT);
                    if ui.add(b).clicked() {
                        self.upd.install(url, ctx);
                    }
                }
                updater::State::Downloading => {
                    ui.spinner();
                    ui.label(RichText::new("Downloading update... the app will restart").color(theme::ORANGE));
                }
                updater::State::Checking => {
                    ui.label(RichText::new("Checking for updates...").color(p.dim));
                }
                updater::State::Error(e) => {
                    ui.label(RichText::new(util::truncate_middle(&e, 50)).color(theme::RED)).on_hover_text(e.clone());
                    if ui.small_button("Retry").clicked() {
                        self.upd.check(ctx);
                    }
                }
                _ => {
                    if ui.add(Button::new("Check for updates").frame(false)).clicked() {
                        self.upd.check(ctx);
                    }
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut cancel_idx = None;
                for (i, j) in self.jobs.iter().enumerate() {
                    let done = j.done.load(Relaxed) as f32;
                    let total = j.total.load(Relaxed).max(1) as f32;
                    if ui.small_button("✖").on_hover_text("Cancel").clicked() {
                        cancel_idx = Some(i);
                    }
                    ui.add(egui::ProgressBar::new((done / total).min(1.0)).desired_width(180.0).text(format!("{}", j.label)));
                }
                if let Some(i) = cancel_idx {
                    self.jobs[i].cancel.store(true, Relaxed);
                }
            });
        });
    }

    // ------------------------------------------------------------ dialogs
    fn dialogs(&mut self, ctx: &Context) {
        let Some(mut d) = self.dialog.take() else { return };
        let mut keep = true;
        let esc = ctx.input(|i| i.key_pressed(Key::Escape));
        let mut refresh = false;
        let mut toast: Option<String> = None;
        let mut next: Option<Dialog> = None;
        let mut run: Option<Act> = None;
        let mut undo_push: Option<UndoOp> = None;
        let cwd = self.ex.cwd.clone();
        let anchor = |w: Window<'static>| w.collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]);

        match &mut d {
            Dialog::Rename { path, text } => {
                anchor(Window::new("Rename")).show(ctx, |ui| {
                    let r = ui.add(TextEdit::singleline(text).desired_width(360.0).margin(vec2(10.0, 8.0)));
                    if ui.memory(|m| m.focused().is_none()) {
                        r.request_focus();
                    }
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.horizontal(|ui| {
                        if widgets::primary_button(ui, "Rename", true).clicked() || enter {
                            match fsops::rename(path, text.trim()) {
                                Ok(to) => {
                                    undo_push = Some(UndoOp::Rename { from: path.clone(), to });
                                    refresh = true;
                                }
                                Err(e) => next = Some(Dialog::Message(e)),
                            }
                            keep = false;
                        }
                        if ui.button("Cancel").clicked() {
                            keep = false;
                        }
                    });
                });
            }
            _ => {}
        }
        // New folder / file handled separately to keep borrows simple
        if let Dialog::NewFolder { text } = &mut d {
            anchor(Window::new("New folder")).show(ctx, |ui| {
                let r = ui.add(TextEdit::singleline(text).desired_width(360.0).margin(vec2(10.0, 8.0)));
                if ui.memory(|m| m.focused().is_none()) {
                    r.request_focus();
                }
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                ui.horizontal(|ui| {
                    if widgets::primary_button(ui, "Create", true).clicked() || enter {
                        match fsops::create_folder(&cwd, text.trim()) {
                            Ok(p) => {
                                undo_push = Some(UndoOp::Created(p));
                                refresh = true;
                            }
                            Err(e) => next = Some(Dialog::Message(e)),
                        }
                        keep = false;
                    }
                    if ui.button("Cancel").clicked() {
                        keep = false;
                    }
                });
            });
        }
        if let Dialog::NewFile { text } = &mut d {
            anchor(Window::new("New file")).show(ctx, |ui| {
                let r = ui.add(TextEdit::singleline(text).desired_width(360.0).margin(vec2(10.0, 8.0)));
                if ui.memory(|m| m.focused().is_none()) {
                    r.request_focus();
                }
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                ui.horizontal(|ui| {
                    if widgets::primary_button(ui, "Create", true).clicked() || enter {
                        match fsops::create_file(&cwd, text.trim()) {
                            Ok(p) => {
                                undo_push = Some(UndoOp::Created(p));
                                refresh = true;
                            }
                            Err(e) => next = Some(Dialog::Message(e)),
                        }
                        keep = false;
                    }
                    if ui.button("Cancel").clicked() {
                        keep = false;
                    }
                });
            });
        }
        match &mut d {
            Dialog::ConfirmDelete { paths, reason } => {
                anchor(Window::new("Delete permanently?")).show(ctx, |ui| {
                    ui.set_max_width(460.0);
                    if let Some(r) = reason {
                        ui.label(RichText::new("The Recycle Bin could not be used for this item.").strong().color(theme::ORANGE));
                        ui.label("This often happens on USB / external drives, phones or when the file is larger than the Recycle Bin allows.");
                        ui.add_space(4.0);
                        ui.label(RichText::new(util::truncate_middle(r, 200)).size(12.0));
                        ui.add_space(6.0);
                    }
                    ui.label(format!("Delete {} item(s) permanently? This cannot be undone.", paths.len()));
                    ui.horizontal(|ui| {
                        if ui.add(Button::new(RichText::new("Delete permanently").color(egui::Color32::WHITE)).fill(theme::RED)).clicked() {
                            match fsops::delete_permanent(paths) {
                                Ok(()) => toast = Some("Deleted".into()),
                                Err(e) => next = Some(Dialog::Message(e)),
                            }
                            refresh = true;
                            keep = false;
                        }
                        if ui.button("Cancel").clicked() {
                            keep = false;
                        }
                    });
                });
            }
            Dialog::Properties(pr) => {
                anchor(Window::new("Properties")).show(ctx, |ui| {
                    ui.label(RichText::new(&pr.name).strong().size(17.0));
                    ui.label(format!("Location:  {}", pr.path.parent().map(|p| p.display().to_string()).unwrap_or_default()));
                    ui.label(format!("Type:  {}", if pr.is_dir { "File folder".to_string() } else { util::type_label(false, &util::ext_of(&pr.name)) }));
                    let sz = pr.size.load(Relaxed);
                    if pr.done.load(Relaxed) {
                        ui.label(format!("Size:  {} ({} bytes)", util::human_size(sz), sz));
                        if pr.is_dir {
                            ui.label(format!("Contains:  {} files", pr.count.load(Relaxed)));
                        }
                    } else {
                        ui.label(format!("Size:  calculating... {}", util::human_size(sz)));
                        ctx.request_repaint_after(Duration::from_millis(200));
                    }
                    ui.separator();
                    ui.label(format!("Created:  {}", util::fmt_time(pr.created)));
                    ui.label(format!("Modified:  {}", util::fmt_time(pr.modified)));
                    ui.label(format!("Accessed:  {}", util::fmt_time(pr.accessed)));
                    ui.label(format!("Read-only:  {}", if pr.readonly { "Yes" } else { "No" }));
                    ui.add_space(6.0);
                    if ui.button("Close").clicked() {
                        keep = false;
                    }
                });
            }
            Dialog::Message(m) => {
                anchor(Window::new("Ashish Explorer")).show(ctx, |ui| {
                    ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                        ui.label(m.as_str());
                    });
                    if ui.button("OK").clicked() {
                        keep = false;
                    }
                });
            }
            Dialog::Permission { action, items, ack, act } => {
                anchor(Window::new("Permission required")).show(ctx, |ui| {
                    ui.set_max_width(520.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("🛡").size(44.0));
                        ui.vertical(|ui| {
                            ui.label(RichText::new(format!("{action} - sensitive item{}", if items.len() > 1 { "s" } else { "" })).strong().size(18.0));
                            ui.label("Ashish Explorer protects important files. Check the details before you continue.");
                        });
                    });
                    ui.separator();
                    ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                        for it in items.iter() {
                            let (tag, col) = match it.risk.level {
                                Level::High => ("HIGH RISK", theme::RED),
                                Level::Medium => ("SENSITIVE", theme::ORANGE),
                            };
                            Frame::none().fill(pal(true).card).rounding(Rounding::same(10.0)).inner_margin(Margin::same(10.0)).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(RichText::new(tag).strong().color(col));
                                egui::Grid::new(Id::new(("perm", &it.path))).num_columns(2).show(ui, |ui| {
                                    for (k, v) in &it.details {
                                        ui.label(RichText::new(k).color(pal(true).dim));
                                        ui.label(util::truncate_middle(v, 70));
                                        ui.end_row();
                                    }
                                });
                                ui.label(RichText::new(format!("Why: {}", it.risk.reason)).color(col));
                                ui.label(format!("What could happen: {}", it.risk.impact));
                            });
                            ui.add_space(4.0);
                        }
                    });
                    ui.checkbox(ack, "I understand the risk and want to continue");
                    ui.horizontal(|ui| {
                        if ui.add_enabled(*ack, Button::new(RichText::new("Allow").color(egui::Color32::WHITE).strong()).fill(theme::RED)).clicked() {
                            run = act.take();
                            keep = false;
                        }
                        if ui.button("Cancel").clicked() {
                            keep = false;
                        }
                    });
                });
            }
            _ => {}
        }
        if esc {
            keep = false;
        }
        if let Some(u) = undo_push {
            self.undo.push(u);
        }
        if refresh {
            self.ex.refresh();
        }
        if let Some(t) = toast {
            self.toast(t);
        }
        if let Some(n) = next {
            self.dialog = Some(n);
        } else if keep {
            self.dialog = Some(d);
        }
        if let Some(a) = run {
            self.bypass = true;
            self.apply(ctx, a);
            self.bypass = false;
        }
    }
}

impl eframe::App for AshishApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        if self.applied.0 != self.cfg.dark {
            theme::apply(ctx, self.cfg.dark);
            self.applied.0 = self.cfg.dark;
        }
        if (self.applied.1 - self.cfg.zoom).abs() > 0.001 {
            ctx.set_zoom_factor(self.cfg.zoom.clamp(0.7, 2.0));
            self.applied.1 = self.cfg.zoom;
        }
        self.poll(ctx);
        self.upd.tick(ctx);
        self.ex.blocked = if self.vault_unlocked { Vec::new() } else { self.cfg.vaults.clone() };
        self.search.skip = self.cfg.vaults.clone();
        self.lib.skip = self.cfg.vaults.clone();
        let p = pal(self.cfg.dark);
        let mut acts = self.shortcuts(ctx);

        // OS file drop (from Windows Explorer into this window)
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if !dropped.is_empty() && self.tab == Tab::Explorer && !self.ex.is_home() {
            let d = self.ex.cwd.clone();
            self.jobs.push(fsops::spawn_paste(dropped, d, false));
        }

        let collapsed = self.collapsed || ctx.screen_rect().width() < 1050.0;
        egui::SidePanel::left("side")
            .exact_width(if collapsed { 72.0 } else { 248.0 })
            .resizable(false)
            .frame(Frame::none().fill(p.panel).inner_margin(Margin::same(12.0)))
            .show(ctx, |ui| self.sidebar(ui, &mut acts, collapsed));

        egui::TopBottomPanel::bottom("status")
            .exact_height(32.0)
            .frame(Frame::none().fill(p.panel).inner_margin(Margin::symmetric(12.0, 2.0)))
            .show(ctx, |ui| self.status_bar(ui, ctx));

        egui::CentralPanel::default().frame(Frame::none().fill(p.bg).inner_margin(Margin::same(16.0))).show(ctx, |ui| match self.tab {
            Tab::Explorer => {
                self.tab_bar(ui);
                ui.add_space(4.0);
                let devices = self.devices.lock().unwrap().clone();
                let cx = UiCtx { can_paste: !self.clip.is_empty(), drives: &self.drives, devices: &devices, apps: &self.apps };
                let a = self.ex.ui(ui, &mut self.cfg, &cx);
                acts.extend(a);
            }
            Tab::Search => {
                let a = self.search.ui(ui, ctx, &self.drives, &self.ex.cwd);
                acts.extend(a);
            }
            Tab::Library => {
                let a = self.lib.ui(ui, ctx, &self.drives, &self.ex.cwd);
                acts.extend(a);
            }
            Tab::Analytics => {
                let a = self.an.ui(ui, ctx, &self.drives, &self.ex.cwd);
                acts.extend(a);
            }
            Tab::Cleaner => {
                let a = self.cl.ui(ui, ctx, &self.drives, &mut self.cfg);
                acts.extend(a);
            }
            Tab::Vault => self.vault_ui(ui),
            Tab::Protection => self.protection_ui(ui),
            Tab::Settings => self.settings_ui(ui, ctx),
        });

        // drag ghost
        if let Some(d) = &self.ex.drag {
            if let Some(pp) = ctx.input(|i| i.pointer.hover_pos()) {
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                let copy = ctx.input(|i| i.modifiers.command);
                egui::Area::new(Id::new("drag_ghost")).order(Order::Tooltip).fixed_pos(pp + vec2(14.0, 14.0)).interactable(false).show(ctx, |ui| {
                    Frame::popup(ui.style()).show(ui, |ui| {
                        ui.label(format!("{} {} item(s)", if copy { "Copy" } else { "Move" }, d.len()));
                    });
                });
            }
        }

        self.dialogs(ctx);
        for a in acts {
            self.apply(ctx, a);
        }
        if ctx.input(|i| i.pointer.any_released()) {
            self.ex.drag = None;
        }
    }
}
