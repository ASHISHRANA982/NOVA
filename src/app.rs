use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

use egui::{
    vec2, Align, Align2, Context, Event, Frame, Key, Layout, Margin, RichText, ScrollArea, TextEdit,
    Window,
};

use crate::analytics::Analytics;
use crate::cleaner::Cleaner;
use crate::config::{self, Config};
use crate::explorer::Explorer;
use crate::fsops::{self, DriveInfo, Job, Props};
use crate::search::Search;
use crate::theme::{self, pal, ACCENT};
use crate::util;
use crate::widgets;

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
    Terminal(PathBuf),
    Analyze(PathBuf),
    Refresh,
    SaveConfig,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Explorer,
    Search,
    Analytics,
    Cleaner,
}

enum Dialog {
    Rename { path: PathBuf, text: String },
    NewFolder { text: String },
    NewFile { text: String },
    ConfirmDelete { paths: Vec<PathBuf> },
    Properties(Props),
    Message(String),
}

pub struct NovaApp {
    cfg: Config,
    tab: Tab,
    ex: Explorer,
    search: Search,
    an: Analytics,
    cl: Cleaner,
    clip: Vec<PathBuf>,
    clip_cut: bool,
    dialog: Option<Dialog>,
    jobs: Vec<Job>,
    toast: Option<(String, Instant)>,
    drives: Vec<DriveInfo>,
    drives_at: Instant,
    applied_dark: Option<bool>,
}

impl NovaApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let cfg = config::load();
        theme::apply(&cc.egui_ctx, cfg.dark);
        let start = dirs::home_dir().unwrap_or_default();
        NovaApp {
            ex: Explorer::new(start, cfg.show_hidden),
            cfg,
            tab: Tab::Explorer,
            search: Search::new(),
            an: Analytics::new(),
            cl: Cleaner::new(),
            clip: Vec::new(),
            clip_cut: false,
            dialog: None,
            jobs: Vec::new(),
            toast: None,
            drives: fsops::drives(),
            drives_at: Instant::now(),
            applied_dark: Some(true),
        }
    }

    fn toast(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), Instant::now()));
    }

    fn poll(&mut self, ctx: &Context) {
        if self.drives_at.elapsed() > Duration::from_secs(5) {
            self.drives = fsops::drives();
            self.drives_at = Instant::now();
        }
        self.search.poll();
        self.an.poll();
        self.cl.poll(&mut self.cfg, ctx);

        let mut finished = Vec::new();
        for (i, j) in self.jobs.iter().enumerate() {
            if j.finished.load(Relaxed) {
                finished.push(i);
            }
        }
        for i in finished.into_iter().rev() {
            let j = self.jobs.remove(i);
            let err = j.error.lock().unwrap().take();
            match err {
                Some(e) => self.dialog = Some(Dialog::Message(e)),
                None => self.toast("Done"),
            }
            self.ex.refresh();
        }
        if !self.jobs.is_empty() || self.search.is_busy() || self.an.is_busy() || self.cl.is_busy() {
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

        if cmd && key(Key::F) {
            self.tab = Tab::Search;
            self.search.focus = true;
        }
        if key(Key::F5) {
            acts.push(Act::Refresh);
        }
        if self.tab != Tab::Explorer {
            return acts;
        }
        let sel = self.ex.selected_paths();
        if (cmd && key(Key::C)) || ev(|e| matches!(e, Event::Copy)) {
            if !sel.is_empty() {
                acts.push(Act::Copy(sel.clone()));
            }
        }
        if (cmd && key(Key::X)) || ev(|e| matches!(e, Event::Cut)) {
            if !sel.is_empty() {
                acts.push(Act::Cut(sel.clone()));
            }
        }
        if (cmd && key(Key::V)) || ev(|e| matches!(e, Event::Paste(_))) {
            acts.push(Act::Paste);
        }
        if cmd && key(Key::A) {
            self.ex.select_all();
        }
        if cmd && key(Key::L) {
            self.ex.start_editing_address();
        }
        if cmd && shift && key(Key::N) {
            acts.push(Act::NewFolder);
        }
        if key(Key::Delete) && !sel.is_empty() {
            acts.push(Act::Delete { paths: sel.clone(), permanent: shift });
        }
        if key(Key::F2) && sel.len() == 1 {
            acts.push(Act::Rename(sel[0].clone()));
        }
        if key(Key::Enter) && sel.len() == 1 {
            acts.push(Act::Open(sel[0].clone()));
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
        if !alt && key(Key::ArrowDown) {
            self.ex.key_nav(true, shift);
        }
        if !alt && key(Key::ArrowUp) {
            self.ex.key_nav(false, shift);
        }
        acts
    }

    // ------------------------------------------------------------ actions

    fn apply(&mut self, ctx: &Context, act: Act) {
        match act {
            Act::Navigate(p) => {
                self.tab = Tab::Explorer;
                self.ex.navigate(p);
            }
            Act::Open(p) => {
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
                    self.paste_into(d);
                }
            }
            Act::PasteInto(d) => self.paste_into(d),
            Act::Rename(p) => {
                let text = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.dialog = Some(Dialog::Rename { path: p, text });
            }
            Act::Delete { paths, permanent } => {
                if paths.is_empty() {
                    return;
                }
                if permanent {
                    self.dialog = Some(Dialog::ConfirmDelete { paths });
                } else {
                    match fsops::trash_paths(&paths) {
                        Ok(()) => self.toast(format!("Moved {} item(s) to the Recycle Bin", paths.len())),
                        Err(e) => self.dialog = Some(Dialog::Message(e)),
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
            Act::Terminal(d) => fsops::open_terminal(&d),
            Act::Analyze(p) => {
                self.tab = Tab::Analytics;
                self.an.scan(p, ctx);
            }
            Act::Refresh => self.ex.refresh(),
            Act::SaveConfig => config::save(&self.cfg),
        }
    }

    fn paste_into(&mut self, dest: PathBuf) {
        if self.clip.is_empty() {
            return;
        }
        let job = fsops::spawn_paste(self.clip.clone(), dest, self.clip_cut);
        self.jobs.push(job);
        if self.clip_cut {
            self.clip.clear();
        }
    }

    // ------------------------------------------------------------ panels

    fn sidebar(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        let dark = self.cfg.dark;
        let p = pal(dark);
        ui.horizontal(|ui| {
            ui.label(RichText::new("◆").size(24.0).color(ACCENT));
            ui.vertical(|ui| {
                ui.label(RichText::new("NOVA FILES").strong().size(17.0));
                ui.label(RichText::new("Personal file system").size(10.5).color(p.dim));
            });
        });
        ui.add_space(10.0);
        for (tab, icon, label) in [
            (Tab::Explorer, "📁", "Explorer"),
            (Tab::Search, "🔍", "Smart Search"),
            (Tab::Analytics, "📊", "Analytics"),
            (Tab::Cleaner, "🧹", "Smart Cleaner"),
        ] {
            if widgets::nav_button(ui, icon, label, self.tab == tab).clicked() {
                self.tab = tab;
                if tab == Tab::Search {
                    self.search.focus = true;
                }
            }
        }
        ui.add_space(6.0);
        ui.separator();
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            widgets::small_title(ui, "Quick access");
            if widgets::place_item(ui, "🖥", "This PC", self.tab == Tab::Explorer && self.ex.is_home()).clicked() {
                acts.push(Act::Navigate(PathBuf::new()));
            }
            for (icon, name, path) in fsops::quick_places() {
                let active = self.tab == Tab::Explorer && self.ex.cwd == path;
                if widgets::place_item(ui, icon, name, active).clicked() {
                    acts.push(Act::Navigate(path));
                }
            }
            if !self.cfg.favorites.is_empty() {
                widgets::small_title(ui, "Favorites");
                let mut remove: Option<usize> = None;
                for (i, f) in self.cfg.favorites.iter().enumerate() {
                    let name = f
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| f.display().to_string());
                    let r = widgets::place_item(ui, "⭐", &name, self.tab == Tab::Explorer && self.ex.cwd == *f);
                    if r.clicked() {
                        acts.push(Act::Navigate(f.clone()));
                    }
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
                let r = widgets::place_item(ui, "💾", &d.display(), active);
                if r.clicked() {
                    acts.push(Act::Navigate(d.mount.clone()));
                }
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), egui::Sense::hover());
                let bar = egui::Rect::from_min_size(rect.min + vec2(10.0, 0.0), vec2(rect.width() - 20.0, 4.0));
                ui.painter().rect_filled(bar, 2.0, p.border);
                ui.painter().rect_filled(
                    egui::Rect::from_min_size(bar.min, vec2(bar.width() * d.pct(), bar.height())),
                    2.0,
                    theme::usage_color(d.pct()),
                );
            }
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let p = pal(self.cfg.dark);
        if let Some((_, t)) = &self.toast {
            if t.elapsed() > Duration::from_secs(4) {
                self.toast = None;
            }
        }
        ui.horizontal_centered(|ui| {
            if ui
                .add(egui::Button::new(if self.cfg.dark { "☀ Light" } else { "🌙 Dark" }).frame(false))
                .clicked()
            {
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
                        ui.label(
                            RichText::new(format!(
                                "{} item(s) on clipboard ({})",
                                self.clip.len(),
                                if self.clip_cut { "cut" } else { "copy" }
                            ))
                            .color(p.dim),
                        );
                    } else {
                        ui.label(RichText::new("Nova Files v0.1").color(p.dim));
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
                    ui.add(
                        egui::ProgressBar::new((done / total).min(1.0))
                            .desired_width(160.0)
                            .text(format!("{}  {}/{}", j.label, util::human_size(done as u64), util::human_size(total as u64))),
                    );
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
        let cwd = self.ex.cwd.clone();

        match &mut d {
            Dialog::Rename { path, text } => {
                Window::new("Rename").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                    let r = ui.add(TextEdit::singleline(text).desired_width(340.0));
                    if ui.memory(|m| m.focused().is_none()) {
                        r.request_focus();
                    }
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.horizontal(|ui| {
                        if widgets::primary_button(ui, "Rename", true).clicked() || enter {
                            match fsops::rename(path, text.trim()) {
                                Ok(_) => {
                                    refresh = true;
                                    keep = false;
                                }
                                Err(e) => {
                                    next = Some(Dialog::Message(e));
                                    keep = false;
                                }
                            }
                        }
                        if ui.button("Cancel").clicked() {
                            keep = false;
                        }
                    });
                });
            }
            Dialog::NewFolder { text } => {
                Window::new("New folder").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                    let r = ui.add(TextEdit::singleline(text).desired_width(340.0));
                    if ui.memory(|m| m.focused().is_none()) {
                        r.request_focus();
                    }
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.horizontal(|ui| {
                        if widgets::primary_button(ui, "Create", true).clicked() || enter {
                            match fsops::create_folder(&cwd, text.trim()) {
                                Ok(_) => refresh = true,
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
            Dialog::NewFile { text } => {
                Window::new("New file").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                    let r = ui.add(TextEdit::singleline(text).desired_width(340.0));
                    if ui.memory(|m| m.focused().is_none()) {
                        r.request_focus();
                    }
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.horizontal(|ui| {
                        if widgets::primary_button(ui, "Create", true).clicked() || enter {
                            match fsops::create_file(&cwd, text.trim()) {
                                Ok(_) => refresh = true,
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
            Dialog::ConfirmDelete { paths } => {
                Window::new("Delete permanently?").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                    ui.label(format!("{} item(s) will be deleted permanently. This cannot be undone.", paths.len()));
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new(RichText::new("Delete").color(egui::Color32::WHITE)).fill(theme::RED)).clicked() {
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
                Window::new("Properties").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                    ui.label(RichText::new(&pr.name).strong().size(16.0));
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
                Window::new("Nova Files").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                    ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                        ui.label(m.as_str());
                    });
                    if ui.button("OK").clicked() {
                        keep = false;
                    }
                });
            }
        }
        if esc {
            keep = false;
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
    }
}

impl eframe::App for NovaApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        if self.applied_dark != Some(self.cfg.dark) {
            theme::apply(ctx, self.cfg.dark);
            self.applied_dark = Some(self.cfg.dark);
        }
        self.poll(ctx);
        let p = pal(self.cfg.dark);
        let mut acts = self.shortcuts(ctx);

        egui::SidePanel::left("side")
            .exact_width(236.0)
            .resizable(false)
            .frame(Frame::none().fill(p.panel).inner_margin(Margin::same(12.0)))
            .show(ctx, |ui| self.sidebar(ui, &mut acts));

        egui::TopBottomPanel::bottom("status")
            .exact_height(30.0)
            .frame(Frame::none().fill(p.panel).inner_margin(Margin::symmetric(12.0, 2.0)))
            .show(ctx, |ui| self.status_bar(ui));

        egui::CentralPanel::default()
            .frame(Frame::none().fill(p.bg).inner_margin(Margin::same(14.0)))
            .show(ctx, |ui| match self.tab {
                Tab::Explorer => {
                    let can_paste = !self.clip.is_empty();
                    let a = self.ex.ui(ui, &mut self.cfg, can_paste, &self.drives);
                    acts.extend(a);
                }
                Tab::Search => {
                    let a = self.search.ui(ui, ctx, &self.drives, &self.ex.cwd);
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
            });

        self.dialogs(ctx);
        for a in acts {
            self.apply(ctx, a);
        }
    }
}
