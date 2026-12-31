use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::SystemTime;

use egui::{
    pos2, vec2, Align, Align2, Button, FontId, Frame, Id, Key, Label, Layout, Margin, Order,
    RichText, Rounding, ScrollArea, Sense, Stroke, TextEdit, TopBottomPanel, Ui,
};
use egui_extras::{Column, TableBuilder};

use crate::app::Act;
use crate::config::Config;
use crate::fsops::{self, DriveInfo, FileItem, Term};
use crate::theme::{self, pal, accent};
use crate::util;
use crate::widgets;
use crate::zipops;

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
    External(&'static str),
    Pdf,
    None,
}

struct PdfState {
    page: u32,
    pages: u32,
    uri: Option<String>,
    bytes: Option<Arc<[u8]>>,
    err: Option<String>,
    rx: Option<Receiver<Result<crate::pdf::PdfPage, String>>>,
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
                "docx" | "pptx" | "xlsx" => match zipops::office_text(&it.path) {
                    Some(t) => PreviewKind::Text(t),
                    None => PreviewKind::None,
                },
                "pdf" => PreviewKind::Pdf,
                "doc" | "xls" | "ppt" | "odt" | "rtf" => PreviewKind::External("Document"),
                "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "flv" | "m4v" | "3gp" => PreviewKind::External("Video"),
                "mp3" | "wav" | "flac" | "m4a" | "ogg" | "aac" | "wma" => PreviewKind::External("Audio"),
                "txt" | "md" | "rs" | "py" | "js" | "ts" | "json" | "xml" | "html" | "css" | "csv"
                | "log" | "toml" | "yaml" | "yml" | "ini" | "java" | "c" | "cpp" | "h" | "sql"
                | "bat" | "cmd" | "jsx" | "tsx" | "properties" | "cfg" => {
                    use std::io::Read;
                    let mut buf = vec![0u8; 6000];
                    let n = std::fs::File::open(&it.path).and_then(|mut f| f.read(&mut buf)).unwrap_or(0);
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

pub struct UiCtx<'a> {
    pub can_paste: bool,
    pub drives: &'a [DriveInfo],
    pub devices: &'a [String],
    pub apps: &'a [(String, PathBuf)],
    pub vaults: &'a [PathBuf],
}

fn sort_items(v: &mut [FileItem], key: SortKey, asc: bool) {
    v.sort_by(|a, b| {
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

pub struct Explorer {
    pub cwd: PathBuf, // empty = "This PC"
    back: Vec<PathBuf>,
    fwd: Vec<PathBuf>,
    base: Vec<FileItem>,
    pub items: Vec<FileItem>, // flattened (with expanded children)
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
    expanded: HashSet<PathBuf>,
    pub drag: Option<Vec<PathBuf>>,
    pub blocked: Vec<PathBuf>,
    ctx: Option<egui::Context>,
    mtp_rx: Option<Receiver<Result<Vec<FileItem>, String>>>,
    loading: bool,
    pdf: Option<PdfState>,
    pdf_gen: u64,
}

impl Explorer {
    pub fn new(start: PathBuf, show_hidden: bool) -> Self {
        let mut e = Explorer {
            cwd: start,
            back: Vec::new(),
            fwd: Vec::new(),
            base: Vec::new(),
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
            expanded: HashSet::new(),
            drag: None,
            blocked: Vec::new(),
            ctx: None,
            mtp_rx: None,
            loading: false,
            pdf: None,
            pdf_gen: 0,
        };
        e.load();
        e
    }

    pub fn title(&self) -> String {
        if self.is_home() {
            "This PC".into()
        } else {
            self.cwd
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.cwd.display().to_string())
        }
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
        if !p.as_os_str().is_empty() && !crate::mtp::is_mtp(&p) && !p.is_dir() {
            self.error = Some(format!("Windows cannot find '{}'.", p.display()));
            return;
        }
        if self.blocked.iter().any(|b| p.starts_with(b)) {
            self.error = Some("🔒 This folder is in your private vault. Unlock the vault first.".into());
            return;
        }
        if push {
            self.back.push(self.cwd.clone());
            self.fwd.clear();
        }
        self.cwd = p;
        self.filter.clear();
        self.expanded.clear();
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
        if crate::mtp::is_mtp(&self.cwd) {
            match crate::mtp::parent(&self.cwd) {
                Some(p) => self.navigate(p),
                None => self.navigate(PathBuf::new()),
            }
            return;
        }
        match self.cwd.parent().map(|p| p.to_path_buf()) {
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

    fn commit_address(&mut self, acts: &mut Vec<Act>) {
        let t = self.address.trim().trim_matches('"').to_string();
        let l = t.to_lowercase();
        let dir = if self.is_home() { dirs::home_dir().unwrap_or_default() } else { self.cwd.clone() };
        // typed commands
        if l == "cmd" || (l.len() >= 3 && "command prompt".starts_with(&l)) {
            acts.push(Act::Terminal(dir, Term::Cmd));
            return;
        }
        if l.len() >= 3 && ("powershell".starts_with(&l) || l == "pwsh") {
            acts.push(Act::Terminal(dir, Term::PowerShell));
            return;
        }
        if l == "wt" || l == "terminal" {
            acts.push(Act::Terminal(dir, Term::WindowsTerminal));
            return;
        }
        if t.is_empty() || l == "this pc" {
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
            self.base.clear();
            self.items.clear();
            self.view.clear();
            return;
        }
        self.mtp_rx = None;
        self.loading = false;
        if crate::mtp::is_mtp(&self.cwd) {
            self.base.clear();
            self.items.clear();
            self.view.clear();
            if crate::mtp::components(&self.cwd).is_empty() {
                return;
            }
            let (tx, rx) = channel();
            let dir = self.cwd.clone();
            let ctx = self.ctx.clone();
            std::thread::spawn(move || {
                let r = crate::mtp::list(&dir);
                let _ = tx.send(r);
                if let Some(c) = ctx {
                    c.request_repaint();
                }
            });
            self.mtp_rx = Some(rx);
            self.loading = true;
            return;
        }
        match fsops::list_dir(&self.cwd, self.show_hidden) {
            Ok(v) => self.base = v,
            Err(e) => {
                self.base.clear();
                self.error = Some(format!("{}: {}", self.cwd.display(), e));
            }
        }
        sort_items(&mut self.base, self.sort_key, self.sort_asc);
        self.flatten();
        self.rebuild_view();
    }

    fn push_with_children(&self, it: &FileItem, depth: u8, out: &mut Vec<FileItem>) {
        let mut c = it.clone();
        c.depth = depth;
        out.push(c);
        if it.is_dir && depth < 6 && self.expanded.contains(&it.path) {
            if let Ok(mut kids) = fsops::list_dir(&it.path, self.show_hidden) {
                sort_items(&mut kids, self.sort_key, self.sort_asc);
                for k in &kids {
                    self.push_with_children(k, depth + 1, out);
                }
            }
        }
    }

    fn flatten(&mut self) {
        let mut out = Vec::new();
        for it in &self.base {
            self.push_with_children(it, 0, &mut out);
        }
        self.items = out;
    }

    pub fn toggle_expand(&mut self, path: &Path) {
        if crate::mtp::is_mtp(path) {
            return;
        }
        let sel = self.selected_paths();
        if !self.expanded.remove(path) {
            self.expanded.insert(path.to_path_buf());
        }
        self.flatten();
        self.rebuild_view();
        self.selected = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, it)| sel.contains(&it.path))
            .map(|(i, _)| i)
            .collect();
    }

    pub fn expand_selected(&mut self, open: bool) {
        if self.selected.len() != 1 {
            return;
        }
        let idx = *self.selected.iter().next().unwrap();
        if let Some(it) = self.items.get(idx) {
            if it.is_dir && self.expanded.contains(&it.path) != open {
                let p = it.path.clone();
                self.toggle_expand(&p);
            }
        }
    }

    fn set_sort(&mut self, k: SortKey) {
        if self.sort_key == k {
            self.sort_asc = !self.sort_asc;
        } else {
            self.sort_key = k;
            self.sort_asc = true;
        }
        self.load();
    }

    pub fn rebuild_view(&mut self) {
        let f = self.filter.to_lowercase();
        self.view = (0..self.items.len())
            .filter(|&i| f.is_empty() || self.items[i].name.to_lowercase().contains(&f))
            .collect();
    }

    pub fn selected_paths(&self) -> Vec<PathBuf> {
        self.selected.iter().filter_map(|&i| self.items.get(i)).map(|it| it.path.clone()).collect()
    }

    pub fn select_all(&mut self) {
        self.selected = self.view.iter().copied().collect();
    }

    pub fn select_none(&mut self) {
        self.selected.clear();
    }

    pub fn invert_selection(&mut self) {
        let all: BTreeSet<usize> = self.view.iter().copied().collect();
        self.selected = all.difference(&self.selected).copied().collect();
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

    pub fn key_nav(&mut self, down: bool, shift: bool) {
        if self.view.is_empty() {
            return;
        }
        let next = match self.anchor {
            None => 0,
            Some(cur) if down => (cur + 1).min(self.view.len() - 1),
            Some(cur) => cur.saturating_sub(1),
        };
        self.click_select(next, false, shift);
        self.anchor = Some(next);
        self.scroll_to = Some(next);
    }

    pub fn key_edge(&mut self, end: bool) {
        if self.view.is_empty() {
            return;
        }
        let i = if end { self.view.len() - 1 } else { 0 };
        self.click_select(i, false, false);
        self.scroll_to = Some(i);
    }

    fn update_preview(&mut self) {
        if self.selected.len() == 1 {
            let idx = *self.selected.iter().next().unwrap();
            if let Some(it) = self.items.get(idx) {
                if self.preview.as_ref().map(|p| p.path != it.path).unwrap_or(true) {
                    let pv = Preview::build(it);
                    let is_pdf = matches!(pv.kind, PreviewKind::Pdf);
                    self.preview = Some(pv);
                    self.pdf = None;
                    if is_pdf {
                        self.pdf_request(0);
                    }
                }
            }
        } else {
            self.preview = None;
        }
    }

    fn pdf_request(&mut self, page: u32) {
        let Some(pv) = &self.preview else { return };
        let path = pv.path.clone();
        let (tx, rx) = channel();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let r = crate::pdf::render(&path, page, 760);
            let _ = tx.send(r);
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
        let st = self.pdf.get_or_insert(PdfState { page, pages: 1, uri: None, bytes: None, err: None, rx: None });
        st.page = page;
        st.err = None;
        st.rx = Some(rx);
    }

    fn poll_async(&mut self, ctx: &egui::Context) {
        if let Some(rx) = self.mtp_rx.take() {
            match rx.try_recv() {
                Ok(Ok(v)) => {
                    self.base = v;
                    sort_items(&mut self.base, self.sort_key, self.sort_asc);
                    self.flatten();
                    self.rebuild_view();
                    self.loading = false;
                }
                Ok(Err(e)) => {
                    self.error = Some(format!("Phone: {e}"));
                    self.loading = false;
                }
                Err(TryRecvError::Empty) => {
                    self.mtp_rx = Some(rx);
                    ctx.request_repaint_after(std::time::Duration::from_millis(200));
                }
                Err(TryRecvError::Disconnected) => self.loading = false,
            }
        }
        let mut done: Option<Result<crate::pdf::PdfPage, String>> = None;
        if let Some(st) = &mut self.pdf {
            if let Some(rx) = st.rx.take() {
                match rx.try_recv() {
                    Ok(r) => done = Some(r),
                    Err(TryRecvError::Empty) => {
                        st.rx = Some(rx);
                        ctx.request_repaint_after(std::time::Duration::from_millis(150));
                    }
                    Err(_) => {}
                }
            }
        }
        if let Some(r) = done {
            self.pdf_gen += 1;
            let g = self.pdf_gen;
            if let Some(st) = &mut self.pdf {
                if let Some(old) = st.uri.take() {
                    ctx.forget_image(&old);
                }
                match r {
                    Ok(pp) => {
                        st.pages = pp.pages;
                        st.uri = Some(format!("bytes://pdf-{g}.png"));
                        st.bytes = Some(Arc::from(pp.png));
                    }
                    Err(e) => st.err = Some(e),
                }
            }
        }
    }

    // ------------------------------------------------------------------ UI

    pub fn ui(&mut self, ui: &mut Ui, cfg: &mut Config, cx: &UiCtx) -> Vec<Act> {
        let mut acts: Vec<Act> = Vec::new();
        let p = pal(ui.visuals().dark_mode);
        self.ctx = Some(ui.ctx().clone());
        let cctx = ui.ctx().clone();
        self.poll_async(&cctx);

        self.toolbar(ui, p, &mut acts);
        ui.add_space(2.0);
        self.command_bar(ui, cfg, cx.can_paste, &mut acts);
        ui.add_space(4.0);

        TopBottomPanel::bottom("ex_status").exact_height(26.0).frame(Frame::none()).show_inside(ui, |ui| {
            ui.horizontal_centered(|ui| {
                if self.is_home() {
                    ui.label(RichText::new(format!("{} drives", cx.drives.len())).color(p.dim));
                } else {
                    let mut s = format!("{} items", self.view.len());
                    if !self.selected.is_empty() {
                        let bytes: u64 = self.selected.iter().filter_map(|&i| self.items.get(i)).map(|it| it.size).sum();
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
            self.home_ui(ui, cfg, cx, &mut acts);
            return acts;
        }

        self.update_preview();
        let full = ui.available_rect_before_wrap();
        let show_prev = cfg.show_preview;
        let bottom = cfg.preview_pos == 1;
        let gap = 10.0;
        let pw = if show_prev && !bottom { 320.0_f32.min(full.width() * 0.45) } else { 0.0 };
        let ph = if show_prev && bottom { 250.0_f32.min(full.height() * 0.45) } else { 0.0 };
        let main_rect = egui::Rect::from_min_max(
            full.min,
            pos2(full.max.x - if pw > 0.0 { pw + gap } else { 0.0 }, full.max.y - if ph > 0.0 { ph + gap } else { 0.0 }),
        );
        if show_prev {
            let prect = if bottom {
                egui::Rect::from_min_max(pos2(full.min.x, full.max.y - ph), full.max)
            } else {
                egui::Rect::from_min_max(pos2(full.max.x - pw, full.min.y), full.max)
            };
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(prect), |ui| {
                ui.set_clip_rect(prect.intersect(ui.clip_rect()));
                Frame::none()
                    .fill(p.panel)
                    .rounding(Rounding::same(theme::round()))
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .inner_margin(Margin::same(14.0))
                    .show(ui, |ui| {
                        let inner = prect.size() - vec2(30.0, 30.0);
                        ui.set_min_size(inner);
                        ui.set_max_size(inner);
                        self.preview_ui(ui, &mut acts);
                    });
            });
        }
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(main_rect), |ui| {
            ui.set_clip_rect(main_rect.intersect(ui.clip_rect()));
            if self.loading {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Reading files from the phone…");
                });
            }
            if let Some(e) = &self.error {
                ui.colored_label(theme::RED, e);
            }
            if cfg.grid_view {
                self.grid_ui(ui, cfg, cx, &mut acts);
            } else {
                self.table_ui(ui, cfg, cx, &mut acts);
            }
        });
        acts
    }

    fn toolbar(&mut self, ui: &mut Ui, p: theme::Pal, acts: &mut Vec<Act>) {
        let released = ui.input(|i| i.pointer.any_released());
        let ptr = ui.input(|i| i.pointer.hover_pos());
        let mut commit = false;
        let mut nav: Option<PathBuf> = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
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
            let bar_w = (ui.available_width() - 280.0).max(240.0);
            let cwd = self.cwd.clone();
            ui.allocate_ui_with_layout(vec2(bar_w, 38.0), Layout::left_to_right(Align::Center), |ui| {
                Frame::none()
                    .fill(p.card)
                    .rounding(Rounding::same(10.0))
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .inner_margin(Margin::symmetric(10.0, 5.0))
                    .show(ui, |ui| {
                        ui.set_width(bar_w - 22.0);
                        ui.set_height(26.0);
                        if self.editing_address {
                            let r = ui.add(
                                TextEdit::singleline(&mut self.address)
                                    .desired_width(f32::INFINITY)
                                    .hint_text("Type a path, or cmd / pow to open a terminal here")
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
                            if crate::mtp::is_mtp(&cwd) {
                                let comps = crate::mtp::components(&cwd);
                                for i in 0..comps.len() {
                                    ui.label(RichText::new("›").color(p.dim));
                                    if ui.add(Button::new(&comps[i]).frame(false)).clicked() {
                                        nav = Some(crate::mtp::build(&comps[..=i]));
                                    }
                                }
                            } else if !cwd.as_os_str().is_empty() {
                                let mut parts: Vec<&Path> = cwd.ancestors().collect();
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
                                    let br = ui.add(Button::new(label).frame(false));
                                    if br.clicked() {
                                        nav = Some(part.to_path_buf());
                                    }
                                    if let (Some(d), Some(pp)) = (&self.drag, ptr) {
                                        if released && br.rect.contains(pp) {
                                            acts.push(Act::Transfer { paths: d.clone(), dest: part.to_path_buf(), copy: false });
                                        }
                                    }
                                }
                            }
                            let rest = ui.available_width().max(4.0);
                            let r = ui.allocate_response(vec2(rest, 24.0), Sense::click());
                            if r.clicked() {
                                self.address = if cwd.as_os_str().is_empty() { "This PC".into() } else { cwd.display().to_string() };
                                self.editing_address = true;
                                self.focus_address = true;
                            }
                        }
                    });
            });
            let r = ui.add(
                TextEdit::singleline(&mut self.filter)
                    .hint_text("🔍 Filter this folder")
                    .margin(vec2(10.0, 8.0))
                    .desired_width(ui.available_width().max(130.0)),
            );
            if r.changed() {
                self.rebuild_view();
                self.selected.clear();
            }
        });
        if commit {
            self.commit_address(acts);
        }
        if let Some(n) = nav {
            self.navigate(n);
        }
    }

    fn command_bar(&mut self, ui: &mut Ui, cfg: &mut Config, can_paste: bool, acts: &mut Vec<Act>) {
        let has_sel = !self.selected.is_empty() && !self.is_home();
        let one_sel = self.selected.len() == 1 && !self.is_home();
        let in_folder = !self.is_home();
        ui.horizontal_wrapped(|ui| {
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
            if widgets::flat_button(ui, "📦 Compress", has_sel).clicked() {
                acts.push(Act::Compress(self.selected_paths()));
            }
            let zip_sel = one_sel && self.selected_paths()[0].extension().map(|e| e.eq_ignore_ascii_case("zip")).unwrap_or(false);
            if widgets::flat_button(ui, "📤 Extract", zip_sel).clicked() {
                acts.push(Act::Extract { zip: self.selected_paths()[0].clone(), here: false });
            }
            if widgets::flat_button(ui, "↩ Undo", true).clicked() {
                acts.push(Act::Undo);
            }
            ui.separator();
            ui.add_enabled_ui(in_folder, |ui| {
                ui.menu_button("Sort", |ui| {
                    for (label, key) in [("Name", SortKey::Name), ("Date modified", SortKey::Modified), ("Type", SortKey::Type), ("Size", SortKey::Size)] {
                        let mark = if self.sort_key == key { "✔ " } else { "    " };
                        if ui.button(format!("{mark}{label}")).clicked() {
                            if self.sort_key != key {
                                self.sort_key = key;
                                self.load();
                            }
                            ui.close_menu();
                        }
                    }
                    ui.separator();
                    if ui.button(if self.sort_asc { "✔ Ascending" } else { "    Ascending" }).clicked() {
                        if !self.sort_asc {
                            self.sort_asc = true;
                            self.load();
                        }
                        ui.close_menu();
                    }
                    if ui.button(if !self.sort_asc { "✔ Descending" } else { "    Descending" }).clicked() {
                        if self.sort_asc {
                            self.sort_asc = false;
                            self.load();
                        }
                        ui.close_menu();
                    }
                });
                ui.menu_button("Select", |ui| {
                    if ui.button("Select all (Ctrl+A)").clicked() {
                        self.select_all();
                        ui.close_menu();
                    }
                    if ui.button("Select none").clicked() {
                        self.select_none();
                        ui.close_menu();
                    }
                    if ui.button("Invert selection (Ctrl+I)").clicked() {
                        self.invert_selection();
                        ui.close_menu();
                    }
                });
            });
            if ui.selectable_label(cfg.grid_view, if cfg.grid_view { "Icons view" } else { "Details view" }).on_hover_text("Switch view").clicked() {
                cfg.grid_view = !cfg.grid_view;
                acts.push(Act::SaveConfig);
            }
            if ui.checkbox(&mut cfg.show_hidden, "Hidden items").changed() {
                self.show_hidden = cfg.show_hidden;
                self.refresh();
                acts.push(Act::SaveConfig);
            }
            if ui.checkbox(&mut cfg.show_preview, "Preview").changed() {
                acts.push(Act::SaveConfig);
            }
        });
    }

    fn home_ui(&mut self, ui: &mut Ui, cfg: &Config, cx: &UiCtx, acts: &mut Vec<Act>) {
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if !cx.devices.is_empty() {
                widgets::small_title(ui, "Phones & portable devices (USB)");
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    for d in cx.devices {
                        if widgets::folder_card(ui, "📱", d, 300.0).on_hover_text("Click to browse this phone here").clicked() {
                            acts.push(Act::OpenDevice(d.clone()));
                        }
                    }
                });
                ui.label(RichText::new("Tip: unlock the phone and choose 'File transfer' as the USB mode, then click the phone.").size(12.0).color(pal(ui.visuals().dark_mode).dim));
                ui.add_space(12.0);
            }
            widgets::small_title(ui, "Devices and drives");
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for d in cx.drives {
                    if widgets::drive_card(ui, d, 320.0).clicked() {
                        acts.push(Act::Navigate(d.mount.clone()));
                    }
                }
            });
            ui.add_space(14.0);
            widgets::small_title(ui, "Quick access");
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for (icon, name, path) in fsops::quick_places(&cfg.default_drive) {
                    if widgets::folder_card(ui, icon, name, 240.0).clicked() {
                        acts.push(Act::Navigate(path));
                    }
                }
            });
            if let Some(d) = &cfg.default_drive {
                ui.add_space(14.0);
                widgets::small_title(ui, &format!("Folders on {}", d.display()));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    for f in fsops::top_folders(d, 40) {
                        let n = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        if widgets::folder_card(ui, "📁", &n, 240.0).clicked() {
                            acts.push(Act::Navigate(f));
                        }
                    }
                });
            }
        });
    }

    fn preview_ui(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let p = pal(ui.visuals().dark_mode);
        let mut pdf_nav: Option<u32> = None;
        match &self.preview {
            None => {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("👁").size(36.0).color(p.dim));
                    ui.label(RichText::new("Select a file to preview").color(p.dim));
                });
            }
            Some(pv) => {
                ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.label(RichText::new(&pv.name).strong().size(16.0));
                    ui.label(RichText::new(util::type_label(pv.is_dir, &pv.ext)).color(p.dim));
                    ui.add_space(6.0);
                    match &pv.kind {
                        PreviewKind::Image => {
                            ui.add(
                                egui::Image::new(format!("file://{}", pv.path.display()))
                                    .max_width(ui.available_width())
                                    .max_height(320.0)
                                    .rounding(Rounding::same(8.0)),
                            );
                        }
                        PreviewKind::Text(t) => {
                            Frame::none().fill(p.card).rounding(Rounding::same(8.0)).inner_margin(Margin::same(8.0)).show(ui, |ui| {
                                ui.add(Label::new(RichText::new(t).monospace().size(12.0)).wrap());
                            });
                        }
                        PreviewKind::Folder(n) => {
                            ui.label(format!("📁  {} items inside", n));
                        }
                        PreviewKind::Pdf => {
                            if let Some(st) = &self.pdf {
                                ui.horizontal(|ui| {
                                    if ui.add_enabled(st.page > 0, Button::new("<")).clicked() {
                                        pdf_nav = Some(st.page.saturating_sub(1));
                                    }
                                    ui.label(format!("Page {} / {}", st.page + 1, st.pages.max(1)));
                                    if ui.add_enabled(st.page + 1 < st.pages, Button::new(">")).clicked() {
                                        pdf_nav = Some(st.page + 1);
                                    }
                                    if ui.button("Open").clicked() {
                                        acts.push(Act::Open(pv.path.clone()));
                                    }
                                });
                                match (&st.uri, &st.bytes, &st.err) {
                                    (_, _, Some(e)) => {
                                        ui.label(RichText::new(format!("Cannot preview: {e}")).color(p.dim));
                                    }
                                    (Some(u), Some(b), _) => {
                                        ui.add(egui::Image::from_bytes(u.clone(), egui::load::Bytes::Shared(b.clone())).max_width(ui.available_width()).rounding(Rounding::same(6.0)));
                                    }
                                    _ => {
                                        ui.horizontal(|ui| {
                                            ui.spinner();
                                            ui.label("Rendering PDF…");
                                        });
                                    }
                                }
                            }
                        }
                        PreviewKind::External(kind) => {
                            ui.add_space(6.0);
                            ui.label(RichText::new(format!("{kind} - opens in your default app")).color(p.dim));
                            ui.add_space(6.0);
                            if widgets::primary_button(ui, "▶ Open / Play", true).clicked() {
                                acts.push(Act::Open(pv.path.clone()));
                            }
                            if ui.button("Open with…").clicked() {
                                acts.push(Act::OpenWith { path: pv.path.clone(), app: None });
                            }
                        }
                        PreviewKind::None => {
                            ui.label(RichText::new("No preview available").color(p.dim));
                            if ui.button("Open").clicked() {
                                acts.push(Act::Open(pv.path.clone()));
                            }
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
        if let Some(pg) = pdf_nav {
            self.pdf_request(pg);
        }
    }

    fn icon_dims(cfg: &Config) -> (f32, f32) {
        match cfg.icon_size {
            0 => (28.0, 15.0),
            2 => (40.0, 24.0),
            _ => (32.0, 19.0),
        }
    }

    fn table_ui(&mut self, ui: &mut Ui, cfg: &Config, cx: &UiCtx, acts: &mut Vec<Act>) {
        let p = pal(ui.visuals().dark_mode);
        let mods = ui.input(|i| i.modifiers);
        let released = ui.input(|i| i.pointer.any_released());
        let ptr = ui.input(|i| i.pointer.hover_pos());
        let ctx = ui.ctx().clone();
        let (row_h, icon_px) = Self::icon_dims(cfg);
        let can_paste = cx.can_paste;
        let mut click: Option<(usize, bool, bool)> = None;
        let mut sort_click: Option<SortKey> = None;
        let mut clear_sel = false;
        let mut drag_start: Option<usize> = None;
        let mut toggle: Option<PathBuf> = None;

        let bg = ui.interact(ui.available_rect_before_wrap(), ui.id().with("ex_bg"), Sense::click());
        if bg.clicked() {
            clear_sel = true;
        }
        let cwd = self.cwd.clone();
        bg.context_menu(|ui| bg_menu(ui, &cwd, can_paste, acts));

        let (sort_key, sort_asc) = (self.sort_key, self.sort_asc);
        let drag_active = self.drag.is_some();
        let drag_paths = self.drag.clone().unwrap_or_default();
        let ctrl_held = mods.command;
        let items = &self.items;
        let view = &self.view;
        let selected = &self.selected;
        let expanded = &self.expanded;

        let mut table = TableBuilder::new(ui)
            .striped(true)
            .resizable(true)
            .sense(Sense::click_and_drag())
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
            .header(30.0, |mut header| {
                for (label, key) in [("Name", SortKey::Name), ("Date modified", SortKey::Modified), ("Type", SortKey::Type), ("Size", SortKey::Size)] {
                    header.col(|ui| {
                        ui.horizontal(|ui| {
                            let r = ui.add(Label::new(RichText::new(label).strong().color(p.dim)).sense(Sense::click()));
                            if sort_key == key {
                                let (rr, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                                widgets::tri(ui.painter(), rr, sort_asc, p.dim);
                            }
                            if r.clicked() {
                                sort_click = Some(key);
                            }
                        });
                    });
                }
            })
            .body(|body| {
                body.rows(row_h, view.len(), |mut row| {
                    let vi = row.index();
                    let idx = view[vi];
                    let it = &items[idx];
                    row.set_selected(selected.contains(&idx));
                    row.col(|ui| {
                        ui.add_space(it.depth as f32 * 18.0);
                        if it.is_dir && !crate::mtp::is_mtp(&it.path) {
                            let open = expanded.contains(&it.path);
                            let (r, rsp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                            widgets::chevron(ui.painter(), r, open, if rsp.hovered() { p.text } else { p.dim });
                            if rsp.on_hover_text("Show / hide contents").clicked() {
                                toggle = Some(it.path.clone());
                            }
                        } else {
                            ui.add_space(18.0);
                        }
                        let icon_col = if it.is_dir { theme::ORANGE } else { p.dim };
                        ui.label(RichText::new(util::file_icon(it.is_dir, &it.ext)).size(icon_px).color(icon_col));
                        let shown = if cx.vaults.contains(&it.path) { format!("🔒 {}", it.name) } else { it.name.clone() };
                        let mut t = RichText::new(shown).size(14.5);
                        if it.hidden {
                            t = t.color(p.dim);
                        }
                        ui.add(Label::new(t).truncate().selectable(false));
                    });
                    row.col(|ui| {
                        ui.add(Label::new(RichText::new(util::fmt_time(it.modified)).color(p.dim)).selectable(false));
                    });
                    row.col(|ui| {
                        ui.add(Label::new(RichText::new(util::type_label(it.is_dir, &it.ext)).color(p.dim)).truncate().selectable(false));
                    });
                    row.col(|ui| {
                        if !it.is_dir {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add(Label::new(RichText::new(util::human_size(it.size)).color(p.dim)).selectable(false));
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
                    if resp.drag_started() {
                        drag_start = Some(vi);
                    }
                    if drag_active && it.is_dir && !drag_paths.contains(&it.path) {
                        if let Some(pp) = ptr {
                            if resp.rect.contains(pp) {
                                if released {
                                    acts.push(Act::Transfer { paths: drag_paths.clone(), dest: it.path.clone(), copy: ctrl_held });
                                } else {
                                    ctx.layer_painter(egui::LayerId::new(Order::Foreground, Id::new("dnd_hl")))
                                        .rect_stroke(resp.rect, Rounding::same(6.0), Stroke::new(2.0_f32, accent()));
                                }
                            }
                        }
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
                        item_menu(ui, it, paths, can_paste, cx.apps, acts);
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
        if let Some(vi) = drag_start {
            if vi < self.view.len() {
                if !self.selected.contains(&self.view[vi]) {
                    self.click_select(vi, false, false);
                }
                self.drag = Some(self.selected_paths());
            }
        }
        if let Some(k) = sort_click {
            self.set_sort(k);
        }
        if let Some(pth) = toggle {
            self.toggle_expand(&pth);
        }
    }

    fn grid_ui(&mut self, ui: &mut Ui, cfg: &Config, cx: &UiCtx, acts: &mut Vec<Act>) {
        let p = pal(ui.visuals().dark_mode);
        let mods = ui.input(|i| i.modifiers);
        let released = ui.input(|i| i.pointer.any_released());
        let ptr = ui.input(|i| i.pointer.hover_pos());
        let can_paste = cx.can_paste;
        let (cell_w, icon_sz) = match cfg.icon_size {
            0 => (96.0, 36.0),
            2 => (150.0, 84.0),
            _ => (118.0, 56.0),
        };
        let cell_h = icon_sz + 44.0;
        let cols = ((ui.available_width() / (cell_w + 6.0)) as usize).max(1);
        let rows = self.view.len().div_ceil(cols);
        let mut click: Option<(usize, bool, bool)> = None;
        let mut drag_start: Option<usize> = None;
        let mut clear_sel = false;
        let cwd = self.cwd.clone();
        let drag_active = self.drag.is_some();
        let drag_paths = self.drag.clone().unwrap_or_default();
        let items = &self.items;
        let view = &self.view;
        let selected = &self.selected;

        ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, cell_h + 6.0, rows, |ui, range| {
            let bg = ui.interact(ui.max_rect(), ui.id().with("grid_bg"), Sense::click());
            if bg.clicked() {
                clear_sel = true;
            }
            bg.context_menu(|ui| bg_menu(ui, &cwd, can_paste, acts));
            for r in range {
                ui.horizontal(|ui| {
                    for c in 0..cols {
                        let vi = r * cols + c;
                        if vi >= view.len() {
                            break;
                        }
                        let idx = view[vi];
                        let it = &items[idx];
                        let (rect, resp) = ui.allocate_exact_size(vec2(cell_w, cell_h), Sense::click_and_drag());
                        let sel = selected.contains(&idx);
                        let fill = if sel { accent().linear_multiply(0.22) } else if resp.hovered() { p.card_hi } else { p.card };
                        ui.painter().rect_filled(rect, Rounding::same(12.0), fill);
                        let icon_rect = egui::Rect::from_center_size(pos2(rect.center().x, rect.top() + icon_sz * 0.65), vec2(icon_sz, icon_sz));
                        let is_img = matches!(it.ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp") && it.size < 4_000_000;
                        if is_img && cfg.icon_size >= 1 {
                            egui::Image::new(format!("file://{}", it.path.display()))
                                .fit_to_exact_size(icon_rect.size())
                                .rounding(Rounding::same(6.0))
                                .paint_at(ui, icon_rect);
                        } else {
                            ui.painter().text(
                                icon_rect.center(),
                                Align2::CENTER_CENTER,
                                util::file_icon(it.is_dir, &it.ext),
                                FontId::proportional(icon_sz * 0.8),
                                if it.is_dir { theme::ORANGE } else { p.dim },
                            );
                        }
                        let max_chars = (cell_w / 7.2) as usize;
                        ui.painter().text(
                            pos2(rect.center().x, rect.bottom() - 18.0),
                            Align2::CENTER_CENTER,
                            util::truncate_middle(&it.name, max_chars),
                            FontId::proportional(13.0),
                            p.text,
                        );
                        if resp.clicked() {
                            click = Some((vi, mods.command, mods.shift));
                        }
                        if resp.double_clicked() {
                            acts.push(Act::Open(it.path.clone()));
                        }
                        if resp.drag_started() {
                            drag_start = Some(vi);
                        }
                        if drag_active && it.is_dir && !drag_paths.contains(&it.path) {
                            if let Some(pp) = ptr {
                                if rect.contains(pp) {
                                    if released {
                                        acts.push(Act::Transfer { paths: drag_paths.clone(), dest: it.path.clone(), copy: mods.command });
                                    } else {
                                        ui.painter().rect_stroke(rect, Rounding::same(12.0), Stroke::new(2.0_f32, accent()));
                                    }
                                }
                            }
                        }
                        if resp.secondary_clicked() && !sel {
                            click = Some((vi, false, false));
                        }
                        resp.on_hover_text(&it.name).context_menu(|ui| {
                            let paths: Vec<PathBuf> = if selected.contains(&idx) {
                                selected.iter().map(|&i| items[i].path.clone()).collect()
                            } else {
                                vec![it.path.clone()]
                            };
                            item_menu(ui, it, paths, can_paste, cx.apps, acts);
                        });
                    }
                });
            }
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
        if let Some(vi) = drag_start {
            if vi < self.view.len() {
                if !self.selected.contains(&self.view[vi]) {
                    self.click_select(vi, false, false);
                }
                self.drag = Some(self.selected_paths());
            }
        }
    }
}

fn bg_menu(ui: &mut Ui, cwd: &Path, can_paste: bool, acts: &mut Vec<Act>) {
    if ui.button("📁  New folder").clicked() {
        acts.push(Act::NewFolder);
        ui.close_menu();
    }
    if ui.button("📄  New text document").clicked() {
        acts.push(Act::NewFile);
        ui.close_menu();
    }
    if ui.button("🔒  New private (hidden) folder").clicked() {
        acts.push(Act::NewVault);
        ui.close_menu();
    }
    ui.separator();
    if ui.add_enabled(can_paste, Button::new("📥  Paste")).clicked() {
        acts.push(Act::Paste);
        ui.close_menu();
    }
    ui.menu_button("💻  Open terminal here", |ui| {
        for (l, t) in [("PowerShell", Term::PowerShell), ("Command Prompt", Term::Cmd), ("Windows Terminal", Term::WindowsTerminal)] {
            if ui.button(l).clicked() {
                acts.push(Act::Terminal(cwd.to_path_buf(), t));
                ui.close_menu();
            }
        }
    });
    if ui.button("🔄  Refresh").clicked() {
        acts.push(Act::Refresh);
        ui.close_menu();
    }
}

pub fn item_menu(ui: &mut Ui, it: &FileItem, paths: Vec<PathBuf>, can_paste: bool, apps: &[(String, PathBuf)], acts: &mut Vec<Act>) {
    let single = paths.len() == 1;
    if ui.button("📂  Open").clicked() {
        acts.push(Act::Open(it.path.clone()));
        ui.close_menu();
    }
    if it.is_dir {
        if ui.button("🗂  Open in new tab").clicked() {
            acts.push(Act::NewTab(it.path.clone()));
            ui.close_menu();
        }
        if ui.button("🪟  Open in new window").clicked() {
            acts.push(Act::NewWindow(it.path.clone()));
            ui.close_menu();
        }
        ui.menu_button("💻  Open in terminal", |ui| {
            for (l, t) in [("PowerShell", Term::PowerShell), ("Command Prompt", Term::Cmd), ("Windows Terminal", Term::WindowsTerminal)] {
                if ui.button(l).clicked() {
                    acts.push(Act::Terminal(it.path.clone(), t));
                    ui.close_menu();
                }
            }
        });
    } else {
        ui.menu_button("🧩  Open with", |ui| {
            for (name, app) in apps {
                if ui.button(name).clicked() {
                    acts.push(Act::OpenWith { path: it.path.clone(), app: Some(app.clone()) });
                    ui.close_menu();
                }
            }
            ui.separator();
            if ui.button("Choose another app…").clicked() {
                acts.push(Act::OpenWith { path: it.path.clone(), app: None });
                ui.close_menu();
            }
        });
    }
    if ui.button("🔎  Show in File Explorer").clicked() {
        acts.push(Act::Reveal(it.path.clone()));
        ui.close_menu();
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
    if ui.button("⧉  Duplicate").clicked() {
        acts.push(Act::Duplicate(paths.clone()));
        ui.close_menu();
    }
    if ui.button("🔗  Copy path").clicked() {
        acts.push(Act::CopyPath(paths.clone()));
        ui.close_menu();
    }
    ui.separator();
    if ui.button("📦  Compress to ZIP").clicked() {
        acts.push(Act::Compress(paths.clone()));
        ui.close_menu();
    }
    if it.ext == "zip" {
        if ui.button("📤  Extract here").clicked() {
            acts.push(Act::Extract { zip: it.path.clone(), here: true });
            ui.close_menu();
        }
        if ui.button("📤  Extract to folder").clicked() {
            acts.push(Act::Extract { zip: it.path.clone(), here: false });
            ui.close_menu();
        }
    }
    if it.is_dir {
        if ui.button("⭐  Pin to favorites").clicked() {
            acts.push(Act::Pin(it.path.clone()));
            ui.close_menu();
        }
        if ui.button("📊  Analyze disk usage").clicked() {
            acts.push(Act::Analyze(it.path.clone()));
            ui.close_menu();
        }
    }
    if ui.button("🛡  Mark as sensitive").clicked() {
        acts.push(Act::Protect(it.path.clone(), true));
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
}
