use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::SystemTime;

use egui::{
    vec2, Align, Button, Frame, Key, Label, Layout, Margin, RichText, Rounding, ScrollArea, Sense,
    SidePanel, Stroke, TextEdit, TopBottomPanel, Ui,
};
use egui_extras::{Column, TableBuilder};

use crate::app::Act;
use crate::config::Config;
use crate::fsops::{self, DriveInfo, FileItem};
use crate::theme::{self, pal};
use crate::util;
use crate::widgets;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Modified,
    Type,
    Size,
}

enum PreviewKind {
    Image,
    Text(String),
    Folder(usize),
    None,
}

struct Preview {
    path: PathBuf,
    name: String,
    is_dir: bool,
    ext: String,
    size: u64,
    modified: Option<SystemTime>,
    kind: PreviewKind,
}

impl Preview {
    fn build(it: &FileItem) -> Preview {
        let kind = if it.is_dir {
            PreviewKind::Folder(std::fs::read_dir(&it.path).map(|r| r.count()).unwrap_or(0))
        } else {
            match it.ext.as_str() {
                "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" if it.size < 25_000_000 => PreviewKind::Image,
                "txt" | "md" | "rs" | "py" | "js" | "ts" | "json" | "xml" | "html" | "css" | "csv"
                | "log" | "toml" | "yaml" | "yml" | "ini" | "java" | "c" | "cpp" | "h" | "sql"
                | "bat" | "cmd" | "jsx" | "tsx" | "properties" | "cfg" => {
                    use std::io::Read;
                    let mut buf = vec![0u8; 6000];
                    let n = std::fs::File::open(&it.path)
                        .and_then(|mut f| f.read(&mut buf))
                        .unwrap_or(0);
                    buf.truncate(n);
                    PreviewKind::Text(String::from_utf8_lossy(&buf).into_owned())
                }
                _ => PreviewKind::None,
            }
        };
        Preview {
            path: it.path.clone(),
            name: it.name.clone(),
            is_dir: it.is_dir,
            ext: it.ext.clone(),
            size: it.size,
            modified: it.modified,
            kind,
        }
    }
}

pub struct Explorer {
    pub cwd: PathBuf, // empty = "This PC"
    back: Vec<PathBuf>,
    fwd: Vec<PathBuf>,
    pub items: Vec<FileItem>,
    pub view: Vec<usize>,
    pub selected: BTreeSet<usize>,
    anchor: Option<usize>,
    pub sort_key: SortKey,
    pub sort_asc: bool,
    pub filter: String,
    pub address: String,
    pub editing_address: bool,
    focus_address: bool,
    pub error: Option<String>,
    pub show_hidden: bool,
    preview: Option<Preview>,
    scroll_to: Option<usize>,
}

impl Explorer {
    pub fn new(start: PathBuf, show_hidden: bool) -> Self {
        let mut e = Explorer {
            cwd: start,
            back: Vec::new(),
            fwd: Vec::new(),
            items: Vec::new(),
            view: Vec::new(),
            selected: BTreeSet::new(),
            anchor: None,
            sort_key: SortKey::Name,
            sort_asc: true,
            filter: String::new(),
            address: String::new(),
            editing_address: false,
            focus_address: false,
            error: None,
            show_hidden,
            preview: None,
            scroll_to: None,
        };
        e.load();
        e
    }

    pub fn is_home(&self) -> bool {
        self.cwd.as_os_str().is_empty()
    }

    pub fn navigate(&mut self, p: PathBuf) {
        if p == self.cwd {
            return;
        }
        self.go(p, true);
    }

    fn go(&mut self, p: PathBuf, push: bool) {
        if !p.as_os_str().is_empty() && !p.is_dir() {
            self.error = Some(format!("Windows cannot find '{}'.", p.display()));
            return;
        }
        if push {
            self.back.push(self.cwd.clone());
            self.fwd.clear();
        }
        self.cwd = p;
        self.filter.clear();
        self.load();
    }

    pub fn back(&mut self) {
        if let Some(p) = self.back.pop() {
            self.fwd.push(self.cwd.clone());
            self.go(p, false);
        }
    }

    pub fn forward(&mut self) {
        if let Some(p) = self.fwd.pop() {
            self.back.push(self.cwd.clone());
            self.go(p, false);
        }
    }

    pub fn up(&mut self) {
        if self.is_home() {
            return;
        }
        let parent = self.cwd.parent().map(|p| p.to_path_buf());
        match parent {
            Some(p) if !p.as_os_str().is_empty() => self.navigate(p),
            _ => self.navigate(PathBuf::new()),
        }
    }

    pub fn refresh(&mut self) {
        self.load();
    }

    pub fn start_editing_address(&mut self) {
        self.address = if self.is_home() { "This PC".into() } else { self.cwd.display().to_string() };
        self.editing_address = true;
        self.focus_address = true;
    }

    fn commit_address(&mut self) {
        let t = self.address.trim().trim_matches('"').to_string();
        if t.is_empty() || t.eq_ignore_ascii_case("this pc") {
            self.navigate(PathBuf::new());
            return;
        }
        let mut t = t;
        if t.len() == 2 && t.ends_with(':') {
            t.push('\\');
        }
        let p = PathBuf::from(t);
        if p.is_file() {
            if let Some(parent) = p.parent() {
                self.navigate(parent.to_path_buf());
            }
        } else {
            self.navigate(p);
        }
    }

    fn load(&mut self) {
        self.selected.clear();
        self.anchor = None;
        self.preview = None;
        self.error = None;
        if self.is_home() {
            self.items.clear();
            self.view.clear();
            return;
        }
        match fsops::list_dir(&self.cwd, self.show_hidden) {
            Ok(v) => self.items = v,
            Err(e) => {
                self.items.clear();
                self.error = Some(format!("{}: {}", self.cwd.display(), e));
            }
        }
        self.sort();
        self.rebuild_view();
    }

    fn sort(&mut self) {
        let key = self.sort_key;
        let asc = self.sort_asc;
        self.items.sort_by(|a, b| {
            if a.is_dir != b.is_dir {
                return b.is_dir.cmp(&a.is_dir);
            }
            let o = match key {
                SortKey::Name => util::natural_cmp(&a.name, &b.name),
                SortKey::Modified => a.modified.cmp(&b.modified),
                SortKey::Type => a.ext.cmp(&b.ext).then_with(|| util::natural_cmp(&a.name, &b.name)),
                SortKey::Size => a.size.cmp(&b.size),
            };
            if asc {
                o
            } else {
                o.reverse()
            }
        });
    }

    fn set_sort(&mut self, k: SortKey) {
        if self.sort_key == k {
            self.sort_asc = !self.sort_asc;
        } else {
            self.sort_key = k;
            self.sort_asc = true;
        }
        self.sort();
        self.selected.clear();
        self.rebuild_view();
    }

    pub fn rebuild_view(&mut self) {
        let f = self.filter.to_lowercase();
        self.view = (0..self.items.len())
            .filter(|&i| f.is_empty() || self.items[i].name.to_lowercase().contains(&f))
            .collect();
    }

    pub fn selected_paths(&self) -> Vec<PathBuf> {
        self.selected
            .iter()
            .filter_map(|&i| self.items.get(i))
            .map(|it| it.path.clone())
            .collect()
    }

    pub fn select_all(&mut self) {
        self.selected = self.view.iter().copied().collect();
    }

    fn click_select(&mut self, vi: usize, ctrl: bool, shift: bool) {
        let idx = self.view[vi];
        if shift {
            let a = self.anchor.unwrap_or(vi);
            let (lo, hi) = (a.min(vi), a.max(vi));
            if !ctrl {
                self.selected.clear();
            }
            for k in lo..=hi {
                self.selected.insert(self.view[k]);
            }
        } else if ctrl {
            if !self.selected.remove(&idx) {
                self.selected.insert(idx);
            }
            self.anchor = Some(vi);
        } else {
            self.selected.clear();
            self.selected.insert(idx);
            self.anchor = Some(vi);
        }
    }

    /// Arrow-key navigation through the visible list.
    pub fn key_nav(&mut self, down: bool, shift: bool) {
        if self.view.is_empty() {
            return;
        }
        let cur = self.anchor.unwrap_or(if down { usize::MAX } else { 0 });
        let next = if cur == usize::MAX {
            0
        } else if down {
            (cur + 1).min(self.view.len() - 1)
        } else {
            cur.saturating_sub(1)
        };
        self.click_select(next, false, shift);
        if shift {
            self.anchor = Some(next);
        }
        self.scroll_to = Some(next);
    }

    fn update_preview(&mut self) {
        if self.selected.len() == 1 {
            let idx = *self.selected.iter().next().unwrap();
            if let Some(it) = self.items.get(idx) {
                let stale = self.preview.as_ref().map(|p| p.path != it.path).unwrap_or(true);
                if stale {
                    self.preview = Some(Preview::build(it));
                }
            }
        } else {
            self.preview = None;
        }
    }

    // ------------------------------------------------------------------ UI

    pub fn ui(&mut self, ui: &mut Ui, cfg: &mut Config, can_paste: bool, drives: &[DriveInfo]) -> Vec<Act> {
        let mut acts: Vec<Act> = Vec::new();
        let dark = ui.visuals().dark_mode;
        let p = pal(dark);

        self.toolbar(ui, p, &mut acts);
        ui.add_space(2.0);
        self.command_bar(ui, cfg, can_paste, &mut acts);
        ui.add_space(4.0);

        // status bar
        TopBottomPanel::bottom("ex_status")
            .exact_height(24.0)
            .frame(Frame::none())
            .show_inside(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    if self.is_home() {
                        ui.label(RichText::new(format!("{} drives", drives.len())).color(p.dim));
                    } else {
                        let mut s = format!("{} items", self.view.len());
                        if !self.selected.is_empty() {
                            let bytes: u64 = self
                                .selected
                                .iter()
                                .filter_map(|&i| self.items.get(i))
                                .map(|it| it.size)
                                .sum();
                            s.push_str(&format!("   |   {} selected", self.selected.len()));
                            if bytes > 0 {
                                s.push_str(&format!("  ({})", util::human_size(bytes)));
                            }
                        }
                        ui.label(RichText::new(s).color(p.dim));
                    }
                });
            });

        if self.is_home() {
            self.home_ui(ui, drives, &mut acts);
            return acts;
        }

        self.update_preview();

        // preview side panel
        if cfg.show_preview {
            SidePanel::right("preview_panel")
                .resizable(true)
                .default_width(280.0)
                .min_width(200.0)
                .frame(
                    Frame::none()
                        .fill(p.panel)
                        .rounding(Rounding::same(12.0))
                        .stroke(Stroke::new(1.0, p.border))
                        .inner_margin(Margin::same(12.0)),
                )
                .show_inside(ui, |ui| self.preview_ui(ui));
        }

        if let Some(e) = &self.error {
            ui.colored_label(theme::RED, e);
        }
        self.table_ui(ui, can_paste, &mut acts);
        acts
    }

    fn toolbar(&mut self, ui: &mut Ui, p: theme::Pal, acts: &mut Vec<Act>) {
        let _ = acts;
        let mut commit = false;
        let mut nav: Option<PathBuf> = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            if ui.add_enabled(!self.back.is_empty(), Button::new("⬅")).on_hover_text("Back (Alt+Left)").clicked() {
                self.back();
            }
            if ui.add_enabled(!self.fwd.is_empty(), Button::new("➡")).on_hover_text("Forward (Alt+Right)").clicked() {
                self.forward();
            }
            if ui.add_enabled(!self.is_home(), Button::new("⬆")).on_hover_text("Up (Alt+Up)").clicked() {
                self.up();
            }
            if ui.button("🔄").on_hover_text("Refresh (F5)").clicked() {
                self.refresh();
            }

            let bar_w = (ui.available_width() - 250.0).max(220.0);
            let cwd = self.cwd.clone();
            ui.allocate_ui_with_layout(vec2(bar_w, 30.0), Layout::left_to_right(Align::Center), |ui| {
                Frame::none()
                    .fill(p.card)
                    .rounding(Rounding::same(8.0))
                    .stroke(Stroke::new(1.0, p.border))
                    .inner_margin(Margin::symmetric(8.0, 3.0))
                    .show(ui, |ui| {
                        ui.set_width(bar_w - 18.0);
                        ui.set_height(22.0);
                        if self.editing_address {
                            let r = ui.add(
                                TextEdit::singleline(&mut self.address)
                                    .desired_width(f32::INFINITY)
                                    .frame(false),
                            );
                            if self.focus_address {
                                r.request_focus();
                                self.focus_address = false;
                            }
                            if r.lost_focus() {
                                if ui.input(|i| i.key_pressed(Key::Enter)) {
                                    commit = true;
                                }
                                self.editing_address = false;
                            }
                        } else {
                            if ui.add(Button::new("🖥").frame(false)).on_hover_text("This PC").clicked() {
                                nav = Some(PathBuf::new());
                            }
                            if !cwd.as_os_str().is_empty() {
                                let mut parts: Vec<&std::path::Path> = cwd.ancestors().collect();
                                parts.reverse();
                                for part in parts {
                                    if part.as_os_str().is_empty() {
                                        continue;
                                    }
                                    ui.label(RichText::new("›").color(p.dim));
                                    let label = part
                                        .file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_else(|| part.display().to_string());
                                    if ui.add(Button::new(label).frame(false)).clicked() {
                                        nav = Some(part.to_path_buf());
                                    }
                                }
                            }
                            let rest = ui.available_width().max(4.0);
                            let r = ui.allocate_response(vec2(rest, 20.0), Sense::click());
                            if r.clicked() {
                                self.address = if cwd.as_os_str().is_empty() {
                                    "This PC".into()
                                } else {
                                    cwd.display().to_string()
                                };
                                self.editing_address = true;
                                self.focus_address = true;
                            }
                        }
                    });
            });

            let r = ui.add(
                TextEdit::singleline(&mut self.filter)
                    .hint_text("🔍 Filter this folder")
                    .desired_width(ui.available_width().max(120.0)),
            );
            if r.changed() {
                self.rebuild_view();
                self.selected.clear();
            }
        });
        if commit {
            self.commit_address();
        }
        if let Some(n) = nav {
            self.navigate(n);
        }
    }

    fn command_bar(&mut self, ui: &mut Ui, cfg: &mut Config, can_paste: bool, acts: &mut Vec<Act>) {
        let has_sel = !self.selected.is_empty() && !self.is_home();
        let one_sel = self.selected.len() == 1 && !self.is_home();
        let in_folder = !self.is_home();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.add_enabled_ui(in_folder, |ui| {
                ui.menu_button("➕ New", |ui| {
                    if ui.button("📁  Folder").clicked() {
                        acts.push(Act::NewFolder);
                        ui.close_menu();
                    }
                    if ui.button("📄  Text document").clicked() {
                        acts.push(Act::NewFile);
                        ui.close_menu();
                    }
                });
            });
            ui.separator();
            if widgets::flat_button(ui, "✂ Cut", has_sel).clicked() {
                acts.push(Act::Cut(self.selected_paths()));
            }
            if widgets::flat_button(ui, "📋 Copy", has_sel).clicked() {
                acts.push(Act::Copy(self.selected_paths()));
            }
            if widgets::flat_button(ui, "📥 Paste", can_paste && in_folder).clicked() {
                acts.push(Act::Paste);
            }
            if widgets::flat_button(ui, "✏ Rename", one_sel).clicked() {
                acts.push(Act::Rename(self.selected_paths()[0].clone()));
            }
            if widgets::flat_button(ui, "🗑 Delete", has_sel).clicked() {
                acts.push(Act::Delete { paths: self.selected_paths(), permanent: false });
            }
            ui.separator();
            ui.add_enabled_ui(in_folder, |ui| {
                ui.menu_button("⇅ Sort", |ui| {
                    for (label, key) in [
                        ("Name", SortKey::Name),
                        ("Date modified", SortKey::Modified),
                        ("Type", SortKey::Type),
                        ("Size", SortKey::Size),
                    ] {
                        let mark = if self.sort_key == key { "✔ " } else { "    " };
                        if ui.button(format!("{mark}{label}")).clicked() {
                            if self.sort_key != key {
                                self.sort_key = key;
                                self.sort();
                                self.selected.clear();
                                self.rebuild_view();
                            }
                            ui.close_menu();
                        }
                    }
                    ui.separator();
                    if ui.button(if self.sort_asc { "✔ Ascending" } else { "    Ascending" }).clicked() {
                        if !self.sort_asc {
                            self.sort_asc = true;
                            self.sort();
                            self.selected.clear();
                            self.rebuild_view();
                        }
                        ui.close_menu();
                    }
                    if ui.button(if !self.sort_asc { "✔ Descending" } else { "    Descending" }).clicked() {
                        if self.sort_asc {
                            self.sort_asc = false;
                            self.sort();
                            self.selected.clear();
                            self.rebuild_view();
                        }
                        ui.close_menu();
                    }
                });
            });
            if ui.checkbox(&mut cfg.show_hidden, "Hidden items").changed() {
                self.show_hidden = cfg.show_hidden;
                self.refresh();
                acts.push(Act::SaveConfig);
            }
            if ui.checkbox(&mut cfg.show_preview, "Preview pane").changed() {
                acts.push(Act::SaveConfig);
            }
        });
    }

    fn home_ui(&mut self, ui: &mut Ui, drives: &[DriveInfo], acts: &mut Vec<Act>) {
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            widgets::small_title(ui, "Devices and drives");
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for d in drives {
                    if widgets::drive_card(ui, d, 300.0).clicked() {
                        acts.push(Act::Navigate(d.mount.clone()));
                    }
                }
            });
            ui.add_space(14.0);
            widgets::small_title(ui, "Quick access");
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for (icon, name, path) in fsops::quick_places() {
                    if widgets::folder_card(ui, icon, name, 220.0).clicked() {
                        acts.push(Act::Navigate(path));
                    }
                }
            });
        });
    }

    fn preview_ui(&mut self, ui: &mut Ui) {
        let p = pal(ui.visuals().dark_mode);
        match &self.preview {
            None => {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("👁").size(34.0).color(p.dim));
                    ui.label(RichText::new("Select a file to preview").color(p.dim));
                });
            }
            Some(pv) => {
                ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.label(RichText::new(&pv.name).strong().size(15.0));
                    ui.label(RichText::new(util::type_label(pv.is_dir, &pv.ext)).color(p.dim));
                    ui.add_space(6.0);
                    match &pv.kind {
                        PreviewKind::Image => {
                            ui.add(
                                egui::Image::new(format!("file://{}", pv.path.display()))
                                    .max_width(ui.available_width())
                                    .max_height(300.0)
                                    .rounding(Rounding::same(8.0)),
                            );
                        }
                        PreviewKind::Text(t) => {
                            Frame::none()
                                .fill(p.card)
                                .rounding(Rounding::same(8.0))
                                .inner_margin(Margin::same(8.0))
                                .show(ui, |ui| {
                                    ui.add(Label::new(RichText::new(t).monospace().size(11.5)).wrap());
                                });
                        }
                        PreviewKind::Folder(n) => {
                            ui.label(format!("📁  {} items inside", n));
                        }
                        PreviewKind::None => {
                            ui.label(RichText::new("No preview available").color(p.dim));
                        }
                    }
                    ui.add_space(8.0);
                    if !pv.is_dir {
                        ui.label(format!("Size:  {}", util::human_size(pv.size)));
                    }
                    ui.label(format!("Modified:  {}", util::fmt_time(pv.modified)));
                });
            }
        }
    }

    fn table_ui(&mut self, ui: &mut Ui, can_paste: bool, acts: &mut Vec<Act>) {
        let p = pal(ui.visuals().dark_mode);
        let mods = ui.input(|i| i.modifiers);
        let mut click: Option<(usize, bool, bool)> = None;
        let mut sort_click: Option<SortKey> = None;
        let mut clear_sel = false;

        // Background (empty area) context menu + click-to-deselect
        let bg = ui.interact(ui.available_rect_before_wrap(), ui.id().with("ex_bg"), Sense::click());
        if bg.clicked() {
            clear_sel = true;
        }
        let cwd = self.cwd.clone();
        bg.context_menu(|ui| {
            if ui.button("📁  New folder").clicked() {
                acts.push(Act::NewFolder);
                ui.close_menu();
            }
            if ui.button("📄  New text document").clicked() {
                acts.push(Act::NewFile);
                ui.close_menu();
            }
            ui.separator();
            if ui.add_enabled(can_paste, Button::new("📥  Paste")).clicked() {
                acts.push(Act::Paste);
                ui.close_menu();
            }
            if ui.button("💻  Open terminal here").clicked() {
                acts.push(Act::Terminal(cwd.clone()));
                ui.close_menu();
            }
            if ui.button("🔄  Refresh").clicked() {
                acts.push(Act::Refresh);
                ui.close_menu();
            }
        });

        let (sort_key, sort_asc) = (self.sort_key, self.sort_asc);
        let items = &self.items;
        let view = &self.view;
        let selected = &self.selected;

        let mut table = TableBuilder::new(ui)
            .striped(true)
            .resizable(true)
            .sense(Sense::click())
            .auto_shrink([false, false])
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::remainder().at_least(180.0).clip(true))
            .column(Column::initial(150.0).at_least(90.0).clip(true))
            .column(Column::initial(110.0).at_least(60.0).clip(true))
            .column(Column::initial(90.0).at_least(60.0).clip(true));
        if let Some(r) = self.scroll_to.take() {
            table = table.scroll_to_row(r, None);
        }

        table
            .header(26.0, |mut header| {
                for (label, key) in [
                    ("Name", SortKey::Name),
                    ("Date modified", SortKey::Modified),
                    ("Type", SortKey::Type),
                    ("Size", SortKey::Size),
                ] {
                    header.col(|ui| {
                        let arrow = if sort_key == key {
                            if sort_asc {
                                " ▲"
                            } else {
                                " ▼"
                            }
                        } else {
                            ""
                        };
                        let r = ui.add(
                            Label::new(RichText::new(format!("{label}{arrow}")).strong().color(p.dim))
                                .sense(Sense::click()),
                        );
                        if r.clicked() {
                            sort_click = Some(key);
                        }
                    });
                }
            })
            .body(|body| {
                body.rows(26.0, view.len(), |mut row| {
                    let vi = row.index();
                    let idx = view[vi];
                    let it = &items[idx];
                    row.set_selected(selected.contains(&idx));
                    let dim = it.hidden;
                    row.col(|ui| {
                        let icon_col = if it.is_dir { theme::ORANGE } else { p.dim };
                        ui.label(RichText::new(util::file_icon(it.is_dir, &it.ext)).size(16.0).color(icon_col));
                        let mut t = RichText::new(&it.name);
                        if dim {
                            t = t.color(p.dim);
                        }
                        ui.add(Label::new(t).truncate().selectable(false));
                    });
                    row.col(|ui| {
                        ui.add(Label::new(RichText::new(util::fmt_time(it.modified)).color(p.dim)).selectable(false));
                    });
                    row.col(|ui| {
                        ui.add(
                            Label::new(RichText::new(util::type_label(it.is_dir, &it.ext)).color(p.dim))
                                .truncate()
                                .selectable(false),
                        );
                    });
                    row.col(|ui| {
                        if !it.is_dir {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add(
                                    Label::new(RichText::new(util::human_size(it.size)).color(p.dim))
                                        .selectable(false),
                                );
                            });
                        }
                    });

                    let resp = row.response();
                    if resp.clicked() {
                        click = Some((vi, mods.command, mods.shift));
                    }
                    if resp.double_clicked() {
                        acts.push(Act::Open(it.path.clone()));
                    }
                    if resp.secondary_clicked() && !selected.contains(&idx) {
                        click = Some((vi, false, false));
                    }
                    resp.context_menu(|ui| {
                        let paths: Vec<PathBuf> = if selected.contains(&idx) {
                            selected.iter().map(|&i| items[i].path.clone()).collect()
                        } else {
                            vec![it.path.clone()]
                        };
                        let single = paths.len() == 1;
                        if ui.button("📂  Open").clicked() {
                            acts.push(Act::Open(it.path.clone()));
                            ui.close_menu();
                        }
                        if ui.button("🔎  Show in File Explorer").clicked() {
                            acts.push(Act::Reveal(it.path.clone()));
                            ui.close_menu();
                        }
                        if it.is_dir {
                            if ui.button("💻  Open terminal here").clicked() {
                                acts.push(Act::Terminal(it.path.clone()));
                                ui.close_menu();
                            }
                            if ui.button("⭐  Pin to favorites").clicked() {
                                acts.push(Act::Pin(it.path.clone()));
                                ui.close_menu();
                            }
                            if ui.button("📊  Analyze disk usage").clicked() {
                                acts.push(Act::Analyze(it.path.clone()));
                                ui.close_menu();
                            }
                        }
                        ui.separator();
                        if ui.button("✂  Cut").clicked() {
                            acts.push(Act::Cut(paths.clone()));
                            ui.close_menu();
                        }
                        if ui.button("📋  Copy").clicked() {
                            acts.push(Act::Copy(paths.clone()));
                            ui.close_menu();
                        }
                        if it.is_dir && ui.add_enabled(can_paste, Button::new("📥  Paste into folder")).clicked() {
                            acts.push(Act::PasteInto(it.path.clone()));
                            ui.close_menu();
                        }
                        if ui.button("🔗  Copy path").clicked() {
                            acts.push(Act::CopyPath(paths.clone()));
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.add_enabled(single, Button::new("✏  Rename")).clicked() {
                            acts.push(Act::Rename(it.path.clone()));
                            ui.close_menu();
                        }
                        if ui.button("🗑  Delete (Recycle Bin)").clicked() {
                            acts.push(Act::Delete { paths: paths.clone(), permanent: false });
                            ui.close_menu();
                        }
                        if ui.button("❌  Delete permanently").clicked() {
                            acts.push(Act::Delete { paths: paths.clone(), permanent: true });
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.add_enabled(single, Button::new("ℹ  Properties")).clicked() {
                            acts.push(Act::Props(it.path.clone()));
                            ui.close_menu();
                        }
                    });
                });
            });

        if clear_sel {
            self.selected.clear();
            self.anchor = None;
        }
        if let Some((vi, ctrl, shift)) = click {
            if vi < self.view.len() {
                self.click_select(vi, ctrl, shift);
            }
        }
        if let Some(k) = sort_click {
            self.set_sort(k);
        }
    }
}
