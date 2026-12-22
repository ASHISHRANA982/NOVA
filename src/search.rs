use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::text::{LayoutJob, TextFormat};
use egui::{
    pos2, vec2, Align2, Color32, ComboBox, FontId, Rect, RichText, Rounding, ScrollArea, Sense,
    Stroke, TextEdit, Ui,
};
use rayon::prelude::*;

use crate::app::Act;
use crate::fsops::{self, DriveInfo};
use crate::theme::{self, pal, ACCENT};
use crate::util::{self, Category};
use crate::widgets;

pub struct Entry {
    pub name: Box<str>,
    pub dir: u32,
    pub size: u64,
    pub modified: i64,
    pub is_dir: bool,
}

pub struct Index {
    pub dirs: Vec<Box<str>>,
    pub entries: Vec<Entry>,
}

impl Index {
    fn full_path(&self, e: &Entry) -> PathBuf {
        Path::new(&*self.dirs[e.dir as usize]).join(&*e.name)
    }
}

struct IndexJob {
    rx: Receiver<Index>,
    count: Arc<AtomicUsize>,
    cancel: Arc<AtomicBool>,
    root: PathBuf,
    started: Instant,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SortMode {
    Best,
    Name,
    Size,
    Modified,
    Path,
}

pub struct Search {
    pub query: String,
    ext: String,
    min_mb: String,
    max_mb: String,
    after: String,
    before: String,
    cat: Option<Category>,
    sort: SortMode,
    include_dirs: bool,
    scope: PathBuf,
    index: Option<Arc<Index>>,
    indexed_root: PathBuf,
    job: Option<IndexJob>,
    results: Vec<u32>,
    counts: [usize; 6], // [all, apps, media, docs, archives, other]
    shown_size: u64,
    dirty: bool,
    pub focus: bool,
    took: Duration,
    selected: Option<usize>,
    started: bool,
    last_indexed_in: Duration,
    pub library: bool,
    pub skip: Vec<PathBuf>,
    lib_sel: Option<u8>,
}

fn contains_ci(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if needle.len() > hay.len() {
        return None;
    }
    let first = needle[0];
    for i in 0..=(hay.len() - needle.len()) {
        if hay[i].to_ascii_lowercase() == first
            && hay[i..i + needle.len()]
                .iter()
                .zip(needle)
                .all(|(a, b)| a.to_ascii_lowercase() == *b)
        {
            return Some(i);
        }
    }
    None
}

impl Search {
    pub fn new(library: bool) -> Self {
        Search {
            query: String::new(),
            ext: String::new(),
            min_mb: String::new(),
            max_mb: String::new(),
            after: String::new(),
            before: String::new(),
            cat: None,
            sort: if library { SortMode::Modified } else { SortMode::Best },
            include_dirs: true,
            scope: PathBuf::new(),
            index: None,
            indexed_root: PathBuf::new(),
            job: None,
            results: Vec::new(),
            counts: [0; 6],
            shown_size: 0,
            dirty: false,
            focus: true,
            took: Duration::ZERO,
            selected: None,
            started: false,
            last_indexed_in: Duration::ZERO,
            library,
            skip: Vec::new(),
            lib_sel: Some(0),
        }
    }

    pub fn poll(&mut self) {
        let res = self.job.as_ref().map(|j| (j.rx.try_recv(), j.root.clone(), j.started));
        if let Some((r, root, started)) = res {
            match r {
                Ok(idx) => {
                    self.index = Some(Arc::new(idx));
                    self.indexed_root = root;
                    self.last_indexed_in = started.elapsed();
                    self.job = None;
                    self.dirty = true;
                }
                Err(TryRecvError::Disconnected) => self.job = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        if self.job.is_some() {
            // keep UI refreshing while indexing
        }
    }

    pub fn is_busy(&self) -> bool {
        self.job.is_some()
    }

    fn start_scope(&mut self, scope: PathBuf, drives: &[DriveInfo], ctx: &egui::Context) {
        let roots = if scope == Path::new("ALL") { drives.iter().map(|d| d.mount.clone()).collect() } else { vec![scope.clone()] };
        self.start_index(scope, roots, ctx);
    }

    fn start_index(&mut self, root: PathBuf, roots: Vec<PathBuf>, ctx: &egui::Context) {
        if let Some(j) = &self.job {
            j.cancel.store(true, Relaxed);
        }
        let (tx, rx) = channel();
        let count = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (c2, cn2, ctx2) = (count.clone(), cancel.clone(), ctx.clone());
        let (skip, library) = (self.skip.clone(), self.library);
        std::thread::spawn(move || {
            let idx = build_index(&roots, &c2, &cn2, &ctx2, &skip, library);
            if !cn2.load(Relaxed) {
                let _ = tx.send(idx);
            }
            ctx2.request_repaint();
        });
        self.scope = root.clone();
        self.job = Some(IndexJob { rx, count, cancel, root, started: Instant::now() });
    }

    fn run(&mut self) {
        self.dirty = false;
        self.selected = None;
        let Some(index) = self.index.clone() else {
            self.results.clear();
            return;
        };
        let t0 = Instant::now();
        let q = self.query.trim().to_lowercase();
        let path_mode = q.contains('\\') || q.contains('/');
        let tokens: Vec<Vec<u8>> = if path_mode {
            vec![q.replace('/', "\\").into_bytes()]
        } else {
            q.split_whitespace().map(|t| t.as_bytes().to_vec()).collect()
        };
        let ext = self.ext.trim().trim_start_matches('.').to_lowercase();
        let min_b = self.min_mb.trim().parse::<f64>().ok().map(|m| (m * 1_048_576.0) as u64);
        let max_b = self.max_mb.trim().parse::<f64>().ok().map(|m| (m * 1_048_576.0) as u64);
        let parse_date = |s: &str, end: bool| -> Option<i64> {
            let d = chrono::NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok()?;
            let t = if end { d.and_hms_opt(23, 59, 59)? } else { d.and_hms_opt(0, 0, 0)? };
            use chrono::TimeZone;
            chrono::Local.from_local_datetime(&t).single().map(|x| x.timestamp())
        };
        let after = parse_date(&self.after, false);
        let before = parse_date(&self.before, true);
        let library = self.library;
        let active = library
            || !tokens.is_empty()
            || !ext.is_empty()
            || min_b.is_some()
            || max_b.is_some()
            || after.is_some()
            || before.is_some();
        if !active {
            self.results.clear();
            self.counts = [0; 6];
            self.shown_size = 0;
            return;
        }
        let file_only = !ext.is_empty() || min_b.is_some() || max_b.is_some();
        let include_dirs = self.include_dirs && !file_only && !library;
        let whole = q.clone();

        // (entry index, score, category)
        let matches: Vec<(u32, u32, u8)> = index
            .entries
            .par_iter()
            .enumerate()
            .filter_map(|(i, e)| {
                if e.is_dir && !include_dirs {
                    return None;
                }
                if !e.is_dir {
                    if let Some(m) = min_b {
                        if e.size < m {
                            return None;
                        }
                    }
                    if let Some(m) = max_b {
                        if e.size > m {
                            return None;
                        }
                    }
                }
                if let Some(a) = after {
                    if e.modified < a {
                        return None;
                    }
                }
                if let Some(b) = before {
                    if e.modified > b {
                        return None;
                    }
                }
                let name = &*e.name;
                let ext_s = if e.is_dir { "" } else { util::ext_slice(name) };
                if !ext.is_empty() && !ext_s.eq_ignore_ascii_case(&ext) {
                    return None;
                }
                let mut score = 0u32;
                if path_mode {
                    let full = format!("{}\\{}", index.dirs[e.dir as usize], name).to_lowercase();
                    let p = contains_ci(full.as_bytes(), &tokens[0])?;
                    score = p as u32;
                } else {
                    for (k, t) in tokens.iter().enumerate() {
                        let p = contains_ci(name.as_bytes(), t)?;
                        if k == 0 {
                            score = p as u32 * 8;
                        }
                    }
                    if !tokens.is_empty() {
                        score += name.len() as u32;
                        let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name);
                        if stem.eq_ignore_ascii_case(&whole) {
                            score = 0;
                        }
                    }
                }
                let cat: u8 = if library {
                    let k = util::kind_of_ext(ext_s);
                    if k == 255 {
                        return None;
                    }
                    k
                } else if e.is_dir {
                    Category::Other.idx() as u8
                } else {
                    util::category_of_ext(ext_s).idx() as u8
                };
                Some((i as u32, score, cat))
            })
            .collect();

        let mut counts = [0usize; 6];
        counts[0] = matches.len();
        let _ = &whole;
        for m in &matches {
            counts[1 + m.2 as usize] += 1;
        }
        let want: Option<u8> = if library { self.lib_sel } else { self.cat.map(|c| c.idx() as u8) };
        let mut sel: Vec<(u32, u32, u8)> = match want {
            None => matches,
            Some(c) => matches.into_iter().filter(|m| m.2 == c).collect(),
        };
        let entries = &index.entries;
        match self.sort {
            SortMode::Best => sel.sort_unstable_by_key(|m| (m.1, m.0)),
            SortMode::Name => sel.sort_by(|a, b| {
                util::natural_cmp(&entries[a.0 as usize].name, &entries[b.0 as usize].name)
            }),
            SortMode::Size => sel.sort_unstable_by(|a, b| {
                entries[b.0 as usize].size.cmp(&entries[a.0 as usize].size)
            }),
            SortMode::Modified => sel.sort_unstable_by(|a, b| {
                entries[b.0 as usize].modified.cmp(&entries[a.0 as usize].modified)
            }),
            SortMode::Path => sel.sort_by(|a, b| {
                let (ea, eb) = (&entries[a.0 as usize], &entries[b.0 as usize]);
                index.dirs[ea.dir as usize]
                    .to_lowercase()
                    .cmp(&index.dirs[eb.dir as usize].to_lowercase())
            }),
        }
        self.shown_size = sel.iter().map(|m| entries[m.0 as usize].size).sum();
        self.results = sel.into_iter().map(|m| m.0).collect();
        self.counts = counts;
        self.took = t0.elapsed();
    }

    pub fn ui(&mut self, ui: &mut Ui, ctx: &egui::Context, drives: &[DriveInfo], cwd: &Path) -> Vec<Act> {
        let mut acts = Vec::new();
        let p = pal(ui.visuals().dark_mode);

        // auto-start first index
        if !self.started {
            self.started = true;
            let root = if self.library {
                PathBuf::from("ALL")
            } else {
                drives
                    .iter()
                    .find(|d| d.short().starts_with('C'))
                    .or(drives.first())
                    .map(|d| d.mount.clone())
                    .or_else(dirs::home_dir)
                    .unwrap_or_else(|| PathBuf::from("/"))
            };
            self.start_scope(root, drives, ctx);
        }

        // ---- header
        ui.horizontal(|ui| {
            ui.label(RichText::new(if self.library { "Library - all drives" } else { "Smart Search" }).size(24.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("⟳ Reindex").clicked() {
                    let r = self.scope.clone();
                    self.start_scope(r, drives, ctx);
                }
                let mut chosen: Option<PathBuf> = None;
                if !self.library {
                ComboBox::from_id_salt("scope")
                    .width(240.0)
                    .selected_text(format!("📍 {}", if self.scope == Path::new("ALL") { "All drives".to_string() } else { util::truncate_middle(&self.scope.display().to_string(), 30) }))
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(self.scope == Path::new("ALL"), "All drives").clicked() {
                            chosen = Some(PathBuf::from("ALL"));
                        }
                        for d in drives {
                            if ui.selectable_label(self.scope == d.mount, d.display()).clicked() {
                                chosen = Some(d.mount.clone());
                            }
                        }
                        if !cwd.as_os_str().is_empty() {
                            let l = format!("Current folder: {}", util::truncate_middle(&cwd.display().to_string(), 28));
                            if ui.selectable_label(self.scope == cwd, l).clicked() {
                                chosen = Some(cwd.to_path_buf());
                            }
                        }
                        if let Some(h) = dirs::home_dir() {
                            if ui.selectable_label(self.scope == h, "User folder").clicked() {
                                chosen = Some(h);
                            }
                        }
                    });
                ui.label(RichText::new("Search in").color(p.dim));
                }
                if let Some(c) = chosen {
                    if c != self.scope || self.index.is_none() {
                        self.start_scope(c, drives, ctx);
                    }
                }
            });
        });

        // ---- status line
        ui.horizontal(|ui| {
            if let Some(j) = &self.job {
                ui.spinner();
                ui.label(
                    RichText::new(format!(
                        "Indexing {} ... {} items found ({:.0}s)",
                        j.root.display(),
                        j.count.load(Relaxed),
                        j.started.elapsed().as_secs_f32()
                    ))
                    .color(theme::ORANGE),
                );
                if ui.small_button("Cancel").clicked() {
                    j.cancel.store(true, Relaxed);
                }
                ctx.request_repaint_after(Duration::from_millis(200));
            } else if let Some(ix) = &self.index {
                ui.label(RichText::new("●").color(theme::BLUE));
                ui.label(
                    RichText::new(format!(
                        "Indexed {} items in {} ({:.1}s)",
                        ix.entries.len(),
                        self.indexed_root.display(),
                        self.last_indexed_in.as_secs_f32()
                    ))
                    .color(p.dim),
                );
            }
        });
        ui.add_space(6.0);

        // ---- search box
        let mut changed = false;
        let r = ui.add_sized(
            [ui.available_width(), 46.0],
            TextEdit::singleline(&mut self.query)
                .hint_text("🔍  Type a file or folder name…  (use \\ for paths, spaces for multiple words)")
                .font(FontId::proportional(20.0))
                .margin(vec2(12.0, 10.0)),
        );
        if self.focus {
            r.request_focus();
            self.focus = false;
        }
        changed |= r.changed();
        ui.add_space(6.0);

        // ---- filters
        ui.horizontal(|ui| {
            for (label, buf, w, hint) in [
                ("Extension", &mut self.ext, 90.0, ".mp4"),
                ("Min size (MB)", &mut self.min_mb, 90.0, "0"),
                ("Max size (MB)", &mut self.max_mb, 90.0, "2048"),
                ("Modified after", &mut self.after, 110.0, "YYYY-MM-DD"),
                ("Modified before", &mut self.before, 110.0, "YYYY-MM-DD"),
            ] {
                ui.vertical(|ui| {
                    ui.label(RichText::new(label).size(11.5).color(p.dim));
                    changed |= ui.add(TextEdit::singleline(buf).hint_text(hint).desired_width(w)).changed();
                });
            }
            ui.vertical(|ui| {
                ui.label(RichText::new(" ").size(11.5));
                changed |= ui.checkbox(&mut self.include_dirs, "Include folders").changed();
            });
        });
        ui.add_space(6.0);

        // ---- category chips + sort
        let mut cat_changed = false;
        ui.horizontal(|ui| {
            if self.library {
                for (i, n) in ["🖼 Images", "🎬 Videos", "📄 Documents", "🎵 Audio"].iter().enumerate() {
                    let c = self.counts[i + 1];
                    if widgets::chip(ui, &format!("{n}  {c}"), self.lib_sel == Some(i as u8)).clicked() {
                        self.lib_sel = Some(i as u8);
                        cat_changed = true;
                    }
                }
            } else {
                let names = ["All", "Apps", "Media", "Docs", "Archives"];
                let cats = [None, Some(Category::Apps), Some(Category::Media), Some(Category::Docs), Some(Category::Archives)];
                for (i, n) in names.iter().enumerate() {
                    let c = self.counts[i];
                    if widgets::chip(ui, &format!("{n}  {c}"), self.cat == cats[i]).clicked() {
                        self.cat = cats[i];
                        cat_changed = true;
                    }
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let before = self.sort;
                ComboBox::from_id_salt("sortmode")
                    .selected_text(match self.sort {
                        SortMode::Best => "Best match",
                        SortMode::Name => "Name",
                        SortMode::Size => "Size (largest)",
                        SortMode::Modified => "Newest",
                        SortMode::Path => "Folder",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.sort, SortMode::Best, "Best match");
                        ui.selectable_value(&mut self.sort, SortMode::Name, "Name");
                        ui.selectable_value(&mut self.sort, SortMode::Size, "Size (largest)");
                        ui.selectable_value(&mut self.sort, SortMode::Modified, "Newest");
                        ui.selectable_value(&mut self.sort, SortMode::Path, "Folder");
                    });
                if before != self.sort {
                    cat_changed = true;
                }
                ui.label(RichText::new("Sort").color(p.dim));
                ui.label(
                    RichText::new(format!(
                        "{} shown · {} · {} ms",
                        self.results.len(),
                        util::human_size(self.shown_size),
                        self.took.as_millis()
                    ))
                    .color(p.dim),
                );
            });
        });
        ui.add_space(6.0);

        if changed || cat_changed || self.dirty {
            self.run();
        }

        // ---- results
        let first_token = self.query.split_whitespace().next().unwrap_or("").to_lowercase();
        let Some(index) = self.index.clone() else {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("Building the search index…").color(p.dim).size(16.0));
            });
            return acts;
        };
        if self.results.is_empty() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("🔍").size(40.0).color(p.dim));
                let msg = if self.query.trim().is_empty() {
                    "Start typing to find any file or folder instantly"
                } else {
                    "No matches"
                };
                ui.label(RichText::new(msg).color(p.dim).size(15.0));
            });
            return acts;
        }

        let row_h = 48.0;
        let mut clicked: Option<usize> = None;
        let results = &self.results;
        let selected = self.selected;
        ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_h, results.len(), |ui, range| {
            for ri in range {
                let e = &index.entries[results[ri] as usize];
                let full = index.full_path(e);
                let w = ui.available_width();
                let (rect, resp) = ui.allocate_exact_size(vec2(w, row_h - 4.0), Sense::click());
                let is_sel = selected == Some(ri);
                let bg = if is_sel {
                    ACCENT.linear_multiply(0.18)
                } else if resp.hovered() {
                    p.card_hi
                } else {
                    p.card
                };
                let pt = ui.painter_at(rect);
                pt.rect_filled(rect, Rounding::same(10.0), bg);
                let ext_s = if e.is_dir { "" } else { util::ext_slice(&e.name) };
                pt.text(
                    pos2(rect.left() + 24.0, rect.center().y),
                    Align2::CENTER_CENTER,
                    util::file_icon(e.is_dir, ext_s),
                    FontId::proportional(22.0),
                    if e.is_dir { theme::ORANGE } else { p.dim },
                );

                // right side: Open / Folder buttons + badges
                let mut right = rect.right() - 10.0;
                let btn_w = 62.0;
                let mut open_hit = false;
                let mut folder_hit = false;
                for (label, flag) in [("Folder", &mut folder_hit), ("Open", &mut open_hit)] {
                    let br = Rect::from_min_size(pos2(right - btn_w, rect.center().y - 13.0), vec2(btn_w, 26.0));
                    let r = ui.interact(br, ui.id().with((label, ri)), Sense::click());
                    pt.rect_filled(br, Rounding::same(13.0), if r.hovered() { ACCENT.linear_multiply(0.3) } else { Color32::TRANSPARENT });
                    pt.rect_stroke(br, Rounding::same(13.0), Stroke::new(1.0, p.border));
                    pt.text(br.center(), Align2::CENTER_CENTER, label, FontId::proportional(12.5), p.text);
                    if r.clicked() {
                        *flag = true;
                    }
                    right = br.left() - 8.0;
                }
                let date = util::fmt_secs(e.modified);
                let size = if e.is_dir { "folder".to_string() } else { util::human_size(e.size) };
                let ext_badge = if e.is_dir { "DIR".to_string() } else if ext_s.is_empty() { "-".into() } else { format!(".{}", ext_s.to_lowercase()) };
                for (txt, bw) in [(date, 86.0), (size, 74.0), (ext_badge, 60.0)] {
                    let br = Rect::from_min_size(pos2(right - bw, rect.center().y - 11.0), vec2(bw, 22.0));
                    pt.rect_stroke(br, Rounding::same(11.0), Stroke::new(1.0, p.border));
                    pt.text(br.center(), Align2::CENTER_CENTER, txt, FontId::proportional(11.5), p.text);
                    right = br.left() - 6.0;
                }

                // name with highlighted match
                let mut job = LayoutJob::default();
                let name = &*e.name;
                let fmt = TextFormat { font_id: FontId::proportional(15.0), color: p.text, ..Default::default() };
                let pos = if first_token.is_empty() { None } else { contains_ci(name.as_bytes(), first_token.as_bytes()) };
                match pos {
                    Some(s) if name.is_char_boundary(s) && name.is_char_boundary(s + first_token.len()) => {
                        let en = s + first_token.len();
                        job.append(&name[..s], 0.0, fmt.clone());
                        let mut hl = fmt.clone();
                        hl.background = ACCENT.linear_multiply(0.35);
                        job.append(&name[s..en], 0.0, hl);
                        job.append(&name[en..], 0.0, fmt.clone());
                    }
                    _ => job.append(name, 0.0, fmt.clone()),
                }
                let text_right = right - 6.0;
                let clip = Rect::from_min_max(pos2(rect.left() + 48.0, rect.top()), pos2(text_right, rect.bottom()));
                let ptc = pt.with_clip_rect(clip);
                let galley = ui.fonts(|f| f.layout_job(job));
                ptc.galley(pos2(rect.left() + 48.0, rect.top() + 6.0), galley, p.text);
                let max_chars = (((text_right - rect.left() - 48.0) / 6.4) as usize).max(10);
                ptc.text(
                    pos2(rect.left() + 48.0, rect.top() + 26.0),
                    Align2::LEFT_TOP,
                    util::truncate_middle(&index.dirs[e.dir as usize], max_chars),
                    FontId::proportional(11.5),
                    p.dim,
                );

                if open_hit {
                    acts.push(Act::Open(full.clone()));
                } else if folder_hit {
                    acts.push(Act::Reveal(full.clone()));
                } else {
                    if resp.clicked() {
                        clicked = Some(ri);
                    }
                    if resp.double_clicked() {
                        acts.push(Act::Open(full.clone()));
                    }
                }
                resp.context_menu(|ui| {
                    if ui.button("📂  Open").clicked() {
                        acts.push(Act::Open(full.clone()));
                        ui.close_menu();
                    }
                    if ui.button("🔎  Show in File Explorer").clicked() {
                        acts.push(Act::Reveal(full.clone()));
                        ui.close_menu();
                    }
                    if ui.button("📁  Open folder in Ashish Explorer").clicked() {
                        let dir = if e.is_dir { full.clone() } else { PathBuf::from(&*index.dirs[e.dir as usize]) };
                        acts.push(Act::Navigate(dir));
                        ui.close_menu();
                    }
                    if ui.button("🔗  Copy path").clicked() {
                        acts.push(Act::CopyPath(vec![full.clone()]));
                        ui.close_menu();
                    }
                    if ui.button("📋  Copy").clicked() {
                        acts.push(Act::Copy(vec![full.clone()]));
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("🗑  Delete (Recycle Bin)").clicked() {
                        acts.push(Act::Delete { paths: vec![full.clone()], permanent: false });
                        ui.close_menu();
                    }
                    if ui.button("ℹ  Properties").clicked() {
                        acts.push(Act::Props(full.clone()));
                        ui.close_menu();
                    }
                });
            }
        });
        if let Some(c) = clicked {
            self.selected = Some(c);
        }
        acts
    }
}

fn build_index(
    roots: &[PathBuf],
    count: &AtomicUsize,
    cancel: &AtomicBool,
    ctx: &egui::Context,
    skip_dirs: &[PathBuf],
    library: bool,
) -> Index {
    let dirs: Mutex<Vec<Box<str>>> = Mutex::new(Vec::new());
    let chunks: Mutex<Vec<Vec<Entry>>> = Mutex::new(Vec::new());
    let skip = |d: &Path| -> bool {
        if skip_dirs.iter().any(|v| d == v.as_path()) {
            return true;
        }
        if library {
            if let Some(n) = d.file_name() {
                let n = n.to_string_lossy().to_lowercase();
                return matches!(
                    n.as_str(),
                    "windows" | "program files" | "program files (x86)" | "programdata" | "$recycle.bin"
                        | "system volume information" | "appdata" | "node_modules" | ".git" | "target"
                );
            }
        }
        false
    };
    for root in roots {
        fsops::par_walk_skip(root, cancel, &skip, &|dir, chunk| {
            let id = {
                let mut d = dirs.lock().unwrap();
                d.push(dir.to_string_lossy().into_owned().into_boxed_str());
                (d.len() - 1) as u32
            };
            let n = chunk.len();
            let v: Vec<Entry> = chunk
                .into_iter()
                .map(|w| Entry { name: w.name.into_boxed_str(), dir: id, size: w.size, modified: w.modified, is_dir: w.is_dir })
                .collect();
            chunks.lock().unwrap().push(v);
            let before = count.fetch_add(n, Relaxed);
            if before / 50_000 != (before + n) / 50_000 {
                ctx.request_repaint();
            }
        });
    }
    let chunks = chunks.into_inner().unwrap();
    let total: usize = chunks.iter().map(|c| c.len()).sum();
    let mut entries = Vec::with_capacity(total);
    for c in chunks {
        entries.extend(c);
    }
    Index { dirs: dirs.into_inner().unwrap(), entries }
}
