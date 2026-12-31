use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui::text::{LayoutJob, TextFormat};
use egui::{pos2, vec2, Align2, Color32, ComboBox, FontId, Rect, RichText, Rounding, ScrollArea, Sense, Stroke, TextEdit, Ui};
use rayon::prelude::*;

use crate::app::Act;
use crate::fsops::DriveInfo;
use crate::index::{Index, IndexHub};
use crate::theme::{self, accent, pal};
use crate::util::{self, Category};
use crate::widgets;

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
    lib_sel: Option<u8>,
    sort: SortMode,
    include_dirs: bool,
    scope: PathBuf, // "ALL", a drive, or a folder
    pub library: bool,
    results: Vec<u32>,
    counts: [usize; 6],
    shown_size: u64,
    dirty: bool,
    pub focus: bool,
    took: Duration,
    selected: Option<usize>,
    gen: u64,
    dir_ok: Vec<bool>,
    dir_ok_key: String,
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
        if hay[i].to_ascii_lowercase() == first && hay[i..i + needle.len()].iter().zip(needle).all(|(a, b)| a.to_ascii_lowercase() == *b) {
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
            lib_sel: Some(0),
            sort: if library { SortMode::Modified } else { SortMode::Best },
            include_dirs: true,
            scope: PathBuf::from("ALL"),
            library,
            results: Vec::new(),
            counts: [0; 6],
            shown_size: 0,
            dirty: false,
            focus: true,
            took: Duration::ZERO,
            selected: None,
            gen: 0,
            dir_ok: Vec::new(),
            dir_ok_key: String::new(),
        }
    }

    fn lower_path(p: &Path) -> String {
        p.display().to_string().replace('/', "\\").to_lowercase().trim_end_matches('\\').to_string()
    }

    fn run(&mut self, index: &Index, drives: &[DriveInfo], vaults: &[PathBuf]) {
        self.dirty = false;
        self.selected = None;
        let t0 = Instant::now();
        let library = self.library;

        // which directories may appear (drive present, scope, junk, vaults)
        let alive: Vec<bool> = index.roots.iter().map(|r| drives.iter().any(|d| d.mount.to_string_lossy() == r.mount.as_str())).collect();
        let scope_l = if self.scope == Path::new("ALL") { String::new() } else { Self::lower_path(&self.scope) };
        let vault_l: Vec<String> = vaults.iter().map(|v| Self::lower_path(v)).collect();
        let key = format!("{}|{}|{:?}|{}|{}", self.gen, scope_l, alive, library, vault_l.join(";"));
        if key != self.dir_ok_key || self.dir_ok.len() != index.dirs.len() {
            self.dir_ok = index
                .dirs
                .par_iter()
                .zip(index.dir_meta.par_iter())
                .map(|(d, m)| {
                    if !alive.get(m.drv as usize).copied().unwrap_or(false) || (library && m.junk) {
                        return false;
                    }
                    if scope_l.is_empty() && vault_l.is_empty() {
                        return true;
                    }
                    let dl = d.replace('/', "\\").to_lowercase();
                    let dl = dl.trim_end_matches('\\');
                    let in_scope = scope_l.is_empty() || dl == scope_l || dl.starts_with(&format!("{scope_l}\\"));
                    let in_vault = vault_l.iter().any(|v| dl == v || dl.starts_with(&format!("{v}\\")));
                    in_scope && !in_vault
                })
                .collect();
            self.dir_ok_key = key;
        }
        let dir_ok = &self.dir_ok;

        let q = self.query.trim().to_lowercase();
        let path_mode = q.contains('\\') || q.contains('/');
        let tokens: Vec<Vec<u8>> = if path_mode { vec![q.replace('/', "\\").into_bytes()] } else { q.split_whitespace().map(|t| t.as_bytes().to_vec()).collect() };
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
        let active = library || !tokens.is_empty() || !ext.is_empty() || min_b.is_some() || max_b.is_some() || after.is_some() || before.is_some();
        if !active {
            self.results.clear();
            self.counts = [0; 6];
            self.shown_size = 0;
            return;
        }
        let file_only = !ext.is_empty() || min_b.is_some() || max_b.is_some();
        let include_dirs = self.include_dirs && !file_only && !library;
        let whole = q.clone();

        let matches: Vec<(u32, u32, u8)> = index
            .entries
            .par_iter()
            .enumerate()
            .filter_map(|(i, e)| {
                if !dir_ok[e.dir as usize] || (e.is_dir && !include_dirs) {
                    return None;
                }
                if !e.is_dir {
                    if min_b.map(|m| e.size < m).unwrap_or(false) || max_b.map(|m| e.size > m).unwrap_or(false) {
                        return None;
                    }
                }
                if after.map(|a| (e.modified as i64) < a).unwrap_or(false) || before.map(|b| (e.modified as i64) > b).unwrap_or(false) {
                    return None;
                }
                let name = index.name(e);
                let ext_s = if e.is_dir { "" } else { util::ext_slice(name) };
                if !ext.is_empty() && !ext_s.eq_ignore_ascii_case(&ext) {
                    return None;
                }
                let mut score = 0u32;
                if path_mode {
                    let full = format!("{}\\{}", index.dir(e), name).to_lowercase();
                    score = contains_ci(full.as_bytes(), &tokens[0])? as u32;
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
        for m in &matches {
            counts[1 + m.2 as usize] += 1;
        }
        let want: Option<u8> = if library { self.lib_sel } else { self.cat.map(|c| c.idx() as u8) };
        let mut sel: Vec<(u32, u32, u8)> = match want {
            None => matches,
            Some(c) => matches.into_iter().filter(|m| m.2 == c).collect(),
        };
        let en = &index.entries;
        match self.sort {
            SortMode::Best => sel.sort_unstable_by_key(|m| (m.1, m.0)),
            SortMode::Name => sel.sort_by(|a, b| util::natural_cmp(index.name(&en[a.0 as usize]), index.name(&en[b.0 as usize]))),
            SortMode::Size => sel.sort_unstable_by(|a, b| en[b.0 as usize].size.cmp(&en[a.0 as usize].size)),
            SortMode::Modified => sel.sort_unstable_by(|a, b| en[b.0 as usize].modified.cmp(&en[a.0 as usize].modified)),
            SortMode::Path => sel.sort_by(|a, b| index.dir(&en[a.0 as usize]).to_lowercase().cmp(&index.dir(&en[b.0 as usize]).to_lowercase())),
        }
        self.shown_size = sel.iter().map(|m| en[m.0 as usize].size).sum();
        self.results = sel.into_iter().map(|m| m.0).collect();
        self.counts = counts;
        self.took = t0.elapsed();
    }

    pub fn ui(&mut self, ui: &mut Ui, ctx: &egui::Context, drives: &[DriveInfo], cwd: &Path, hub: &mut IndexHub, vaults: &[PathBuf]) -> Vec<Act> {
        let mut acts = Vec::new();
        let p = pal(ui.visuals().dark_mode);
        if !hub.started {
            hub.start(drives, vaults.to_vec(), false, ctx);
        }
        if hub.generation != self.gen {
            self.gen = hub.generation;
            self.dirty = true;
        }

        ui.horizontal(|ui| {
            ui.label(RichText::new(if self.library { "Library - all drives" } else { "Smart Search" }).size(26.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("⟳ Rescan drives").on_hover_text("Only needed if results look outdated. New drives are scanned automatically.").clicked() {
                    hub.start(drives, vaults.to_vec(), true, ctx);
                }
                if !self.library {
                    let mut chosen: Option<PathBuf> = None;
                    let label = if self.scope == Path::new("ALL") { "All drives".to_string() } else { util::truncate_middle(&self.scope.display().to_string(), 30) };
                    ComboBox::from_id_salt("scope").width(240.0).selected_text(format!("📍 {label}")).show_ui(ui, |ui| {
                        if ui.selectable_label(self.scope == Path::new("ALL"), "All drives").clicked() {
                            chosen = Some(PathBuf::from("ALL"));
                        }
                        for d in drives {
                            if ui.selectable_label(self.scope == d.mount, d.display()).clicked() {
                                chosen = Some(d.mount.clone());
                            }
                        }
                        if !cwd.as_os_str().is_empty() && !crate::mtp::is_mtp(cwd) {
                            let l = format!("Current folder: {}", util::truncate_middle(&cwd.display().to_string(), 28));
                            if ui.selectable_label(self.scope == cwd, l).clicked() {
                                chosen = Some(cwd.to_path_buf());
                            }
                        }
                    });
                    ui.label(RichText::new("Search in").color(p.dim));
                    if let Some(c) = chosen {
                        self.scope = c;
                        self.dirty = true;
                    }
                }
            });
        });

        ui.horizontal(|ui| {
            if let Some((n, secs, label)) = hub.progress() {
                ui.spinner();
                ui.label(RichText::new(format!("{label}... {n} items ({secs:.0}s) - runs in the background")).color(theme::ORANGE));
                if ui.small_button("Cancel").clicked() {
                    hub.cancel();
                }
                ctx.request_repaint_after(Duration::from_millis(250));
            } else if let Some(ix) = &hub.index {
                let when = chrono::DateTime::from_timestamp(ix.built_at, 0).map(|d| d.with_timezone(&chrono::Local).format("%d-%m-%Y %H:%M").to_string()).unwrap_or_default();
                ui.label(RichText::new("●").color(theme::BLUE));
                ui.label(RichText::new(format!("{} items indexed - saved index from {when} (no rescan needed)", ix.entries.len())).color(p.dim));
            }
        });
        ui.add_space(6.0);

        let mut changed = false;
        let r = ui.add_sized(
            [ui.available_width(), 50.0],
            TextEdit::singleline(&mut self.query)
                .hint_text(if self.library { "🔍  Filter by name…" } else { "🔍  Type a file or folder name…  (use \\ for paths, spaces for several words)" })
                .font(FontId::proportional(20.0))
                .margin(vec2(14.0, 12.0)),
        );
        if self.focus {
            r.request_focus();
            self.focus = false;
        }
        changed |= r.changed();
        ui.add_space(6.0);

        ui.horizontal_wrapped(|ui| {
            for (label, buf, w, hint) in [
                ("Extension", &mut self.ext, 90.0, ".mp4"),
                ("Min size (MB)", &mut self.min_mb, 90.0, "0"),
                ("Max size (MB)", &mut self.max_mb, 90.0, "2048"),
                ("Modified after", &mut self.after, 120.0, "YYYY-MM-DD"),
                ("Modified before", &mut self.before, 120.0, "YYYY-MM-DD"),
            ] {
                ui.vertical(|ui| {
                    ui.label(RichText::new(label).size(11.5).color(p.dim));
                    changed |= ui.add(TextEdit::singleline(buf).hint_text(hint).desired_width(w).margin(vec2(10.0, 8.0))).changed();
                });
            }
            if !self.library {
                ui.vertical(|ui| {
                    ui.label(RichText::new(" ").size(11.5));
                    changed |= ui.checkbox(&mut self.include_dirs, "Include folders").changed();
                });
            }
        });
        ui.add_space(6.0);

        let mut cat_changed = false;
        ui.horizontal_wrapped(|ui| {
            if self.library {
                for (i, n) in ["🖼 Images", "🎬 Videos", "📄 Documents", "🎵 Audio"].iter().enumerate() {
                    if widgets::chip(ui, &format!("{n}  {}", self.counts[i + 1]), self.lib_sel == Some(i as u8)).clicked() {
                        self.lib_sel = Some(i as u8);
                        cat_changed = true;
                    }
                }
            } else {
                let names = ["All", "Apps", "Media", "Docs", "Archives"];
                let cats = [None, Some(Category::Apps), Some(Category::Media), Some(Category::Docs), Some(Category::Archives)];
                for (i, n) in names.iter().enumerate() {
                    if widgets::chip(ui, &format!("{n}  {}", self.counts[i]), self.cat == cats[i]).clicked() {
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
                ui.label(RichText::new(format!("{} shown · {} · {} ms", self.results.len(), util::human_size(self.shown_size), self.took.as_millis())).color(p.dim));
            });
        });
        ui.add_space(6.0);

        let Some(index) = hub.index.clone() else {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("Preparing the file index (one time only)…").color(p.dim).size(16.0));
            });
            return acts;
        };
        if changed || cat_changed || self.dirty {
            self.run(&index, drives, vaults);
        }

        let first_token = self.query.split_whitespace().next().unwrap_or("").to_lowercase();
        if self.results.is_empty() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("🔍").size(40.0).color(p.dim));
                let msg = if self.query.trim().is_empty() && !self.library { "Start typing to find any file or folder instantly" } else { "No matches" };
                ui.label(RichText::new(msg).color(p.dim).size(15.0));
            });
            return acts;
        }

        let row_h = 52.0;
        let mut clicked: Option<usize> = None;
        let results = &self.results;
        let selected = self.selected;
        ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_h, results.len(), |ui, range| {
            for ri in range {
                let e = &index.entries[results[ri] as usize];
                let name = index.name(e);
                let full = index.full_path(e);
                let w = ui.available_width();
                let (rect, resp) = ui.allocate_exact_size(vec2(w, row_h - 4.0), Sense::click());
                let is_sel = selected == Some(ri);
                let bg = if is_sel { accent().linear_multiply(0.18) } else if resp.hovered() { p.card_hi } else { p.card };
                let pt = ui.painter_at(rect);
                pt.rect_filled(rect, Rounding::same(theme::round()), bg);
                let ext_s = if e.is_dir { "" } else { util::ext_slice(name) };
                pt.text(pos2(rect.left() + 26.0, rect.center().y), Align2::CENTER_CENTER, util::file_icon(e.is_dir, ext_s), FontId::proportional(22.0), if e.is_dir { theme::ORANGE } else { p.dim });

                let mut right = rect.right() - 10.0;
                let btn_w = 66.0;
                let mut open_hit = false;
                let mut folder_hit = false;
                for (label, flag) in [("Folder", &mut folder_hit), ("Open", &mut open_hit)] {
                    let br = Rect::from_min_size(pos2(right - btn_w, rect.center().y - 14.0), vec2(btn_w, 28.0));
                    let r = ui.interact(br, ui.id().with((label, ri)), Sense::click());
                    pt.rect_filled(br, Rounding::same(14.0), if r.hovered() { accent().linear_multiply(0.3) } else { Color32::TRANSPARENT });
                    pt.rect_stroke(br, Rounding::same(14.0), Stroke::new(1.0_f32, p.border));
                    pt.text(br.center(), Align2::CENTER_CENTER, label, FontId::proportional(13.0), p.text);
                    if r.clicked() {
                        *flag = true;
                    }
                    right = br.left() - 8.0;
                }
                let date = util::fmt_secs(e.modified as i64);
                let size = if e.is_dir { "folder".to_string() } else { util::human_size(e.size) };
                let ext_badge = if e.is_dir { "DIR".to_string() } else if ext_s.is_empty() { "-".into() } else { format!(".{}", ext_s.to_lowercase()) };
                for (txt, bw) in [(date, 90.0), (size, 76.0), (ext_badge, 62.0)] {
                    let br = Rect::from_min_size(pos2(right - bw, rect.center().y - 11.0), vec2(bw, 22.0));
                    pt.rect_stroke(br, Rounding::same(11.0), Stroke::new(1.0_f32, p.border));
                    pt.text(br.center(), Align2::CENTER_CENTER, txt, FontId::proportional(11.5), p.text);
                    right = br.left() - 6.0;
                }

                let mut job = LayoutJob::default();
                let fmt = TextFormat { font_id: FontId::proportional(15.0), color: p.text, ..Default::default() };
                let pos = if first_token.is_empty() { None } else { contains_ci(name.as_bytes(), first_token.as_bytes()) };
                match pos {
                    Some(s) if name.is_char_boundary(s) && name.is_char_boundary(s + first_token.len()) => {
                        let en = s + first_token.len();
                        job.append(&name[..s], 0.0, fmt.clone());
                        let mut hl = fmt.clone();
                        hl.background = accent().linear_multiply(0.35);
                        job.append(&name[s..en], 0.0, hl);
                        job.append(&name[en..], 0.0, fmt.clone());
                    }
                    _ => job.append(name, 0.0, fmt.clone()),
                }
                let text_right = right - 6.0;
                let clip = Rect::from_min_max(pos2(rect.left() + 50.0, rect.top()), pos2(text_right, rect.bottom()));
                let ptc = pt.with_clip_rect(clip);
                let galley = ui.fonts(|f| f.layout_job(job));
                ptc.galley(pos2(rect.left() + 50.0, rect.top() + 7.0), galley, p.text);
                let max_chars = (((text_right - rect.left() - 50.0) / 6.4) as usize).max(10);
                ptc.text(pos2(rect.left() + 50.0, rect.top() + 28.0), Align2::LEFT_TOP, util::truncate_middle(index.dir(e), max_chars), FontId::proportional(11.5), p.dim);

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
                    if ui.button("📁  Open folder in Ashish Explorer").clicked() {
                        let dir = if e.is_dir { full.clone() } else { PathBuf::from(index.dir(e)) };
                        acts.push(Act::Navigate(dir));
                        ui.close_menu();
                    }
                    if ui.button("🔎  Show in File Explorer").clicked() {
                        acts.push(Act::Reveal(full.clone()));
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
