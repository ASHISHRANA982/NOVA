use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{
    pos2, vec2, Align, Align2, Color32, FontId, Frame, Layout, Pos2, Rect, RichText,
    Rounding, ScrollArea, Sense, Shape, SidePanel, Stroke, TextEdit, Ui,
};

use crate::app::Act;
use crate::fsops::{self, DriveInfo};
use crate::theme::{self, pal, accent, PALETTE};
use crate::util::{self, Category};
use crate::widgets;

const FILES_KEY: &str = "(files in this folder)";

pub struct Bucket {
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
    pub is_dir: bool,
}

pub struct ScanResult {
    pub root: PathBuf,
    pub total: u64,
    pub files: u64,
    pub buckets: Vec<Bucket>,
    pub largest: Vec<(PathBuf, u64)>,
    pub by_cat: [u64; 5],
    pub took: Duration,
}

struct ScanJob {
    rx: Receiver<ScanResult>,
    files: Arc<AtomicU64>,
    bytes: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    root: PathBuf,
    started: Instant,
}

pub struct Analytics {
    pub root: PathBuf,
    path_text: String,
    job: Option<ScanJob>,
    result: Option<ScanResult>,
    started: bool,
    menu_target: Option<usize>,
}

struct Acc {
    buckets: HashMap<String, u64>,
    cats: [u64; 5],
    files: u64,
    largest: BinaryHeap<Reverse<(u64, PathBuf)>>,
}

impl Analytics {
    pub fn new() -> Self {
        Analytics {
            root: PathBuf::new(),
            path_text: String::new(),
            job: None,
            result: None,
            started: false,
            menu_target: None,
        }
    }

    pub fn is_busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn poll(&mut self) {
        let res = self.job.as_ref().map(|j| j.rx.try_recv());
        match res {
            Some(Ok(r)) => {
                self.result = Some(r);
                self.job = None;
            }
            Some(Err(TryRecvError::Disconnected)) => self.job = None,
            _ => {}
        }
    }

    pub fn scan(&mut self, root: PathBuf, ctx: &egui::Context) {
        if let Some(j) = &self.job {
            j.cancel.store(true, Relaxed);
        }
        self.started = true;
        self.path_text = root.display().to_string();
        self.root = root.clone();
        let (tx, rx) = channel();
        let files = Arc::new(AtomicU64::new(0));
        let bytes = Arc::new(AtomicU64::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (f2, b2, c2, r2, ctx2) = (files.clone(), bytes.clone(), cancel.clone(), root.clone(), ctx.clone());
        std::thread::spawn(move || {
            let t0 = Instant::now();
            let acc = Mutex::new(Acc {
                buckets: HashMap::new(),
                cats: [0; 5],
                files: 0,
                largest: BinaryHeap::new(),
            });
            fsops::par_walk(&r2, &c2, &|dir, chunk| {
                let key: Option<String> = dir
                    .strip_prefix(&r2)
                    .ok()
                    .and_then(|r| r.components().next())
                    .map(|c| c.as_os_str().to_string_lossy().into_owned());
                let mut sum = 0u64;
                let mut n = 0u64;
                let mut a = acc.lock().unwrap();
                for w in &chunk {
                    if w.is_dir {
                        if key.is_none() {
                            a.buckets.entry(w.name.clone()).or_insert(0);
                        }
                        continue;
                    }
                    sum += w.size;
                    n += 1;
                    a.cats[util::category_of_name(&w.name).idx()] += w.size;
                    let min = a.largest.peek().map(|r| r.0 .0).unwrap_or(0);
                    if a.largest.len() < 200 || w.size > min {
                        a.largest.push(Reverse((w.size, dir.join(&w.name))));
                        if a.largest.len() > 200 {
                            a.largest.pop();
                        }
                    }
                }
                a.files += n;
                let k = key.unwrap_or_else(|| FILES_KEY.to_string());
                *a.buckets.entry(k).or_insert(0) += sum;
                f2.fetch_add(n, Relaxed);
                b2.fetch_add(sum, Relaxed);
            });
            let a = acc.into_inner().unwrap();
            let mut buckets: Vec<Bucket> = a
                .buckets
                .into_iter()
                .map(|(name, size)| {
                    let is_dir = name != FILES_KEY;
                    Bucket {
                        path: if is_dir { r2.join(&name) } else { r2.clone() },
                        name,
                        size,
                        is_dir,
                    }
                })
                .collect();
            buckets.sort_by(|a, b| b.size.cmp(&a.size));
            let mut largest: Vec<(PathBuf, u64)> = a.largest.into_iter().map(|r| (r.0 .1, r.0 .0)).collect();
            largest.sort_by(|a, b| b.1.cmp(&a.1));
            let total = buckets.iter().map(|b| b.size).sum();
            if !c2.load(Relaxed) {
                let _ = tx.send(ScanResult {
                    root: r2,
                    total,
                    files: a.files,
                    buckets,
                    largest,
                    by_cat: a.cats,
                    took: t0.elapsed(),
                });
            }
            ctx2.request_repaint();
        });
        self.job = Some(ScanJob { rx, files, bytes, cancel, root, started: Instant::now() });
    }

    pub fn ui(&mut self, ui: &mut Ui, ctx: &egui::Context, drives: &[DriveInfo], cwd: &Path) -> Vec<Act> {
        let mut acts = Vec::new();
        let p = pal(ui.visuals().dark_mode);

        if !self.started {
            let start = drives.first().map(|d| d.mount.clone()).or_else(dirs::home_dir).unwrap_or_default();
            self.scan(start, ctx);
        }

        // ---------- header
        ui.horizontal(|ui| {
            ui.label(RichText::new("Storage Analytics").size(24.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::primary_button(ui, "Scan", true).clicked() {
                    let r = PathBuf::from(self.path_text.trim());
                    if r.is_dir() {
                        self.scan(r, ctx);
                    }
                }
                ui.add(TextEdit::singleline(&mut self.path_text).desired_width(320.0).hint_text("Folder or drive path"));
                if ui.button("Use Explorer folder").clicked() && !cwd.as_os_str().is_empty() {
                    self.scan(cwd.to_path_buf(), ctx);
                }
                if ui.add_enabled(self.root.parent().is_some(), egui::Button::new("⬆ Up")).clicked() {
                    if let Some(par) = self.root.parent() {
                        let par = par.to_path_buf();
                        self.scan(par, ctx);
                    }
                }
            });
        });
        ui.horizontal(|ui| {
            for d in drives {
                if widgets::chip(ui, &d.display(), self.root == d.mount).clicked() {
                    self.scan(d.mount.clone(), ctx);
                }
            }
        });
        ui.add_space(6.0);

        if let Some(j) = &self.job {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    RichText::new(format!(
                        "Scanning {} ... {} files · {} ({:.0}s)",
                        j.root.display(),
                        j.files.load(Relaxed),
                        util::human_size(j.bytes.load(Relaxed)),
                        j.started.elapsed().as_secs_f32()
                    ))
                    .color(theme::ORANGE),
                );
                if ui.small_button("Cancel").clicked() {
                    j.cancel.store(true, Relaxed);
                }
            });
            ctx.request_repaint_after(Duration::from_millis(200));
        }

        // ---------- right column
        let mut scan_into: Option<PathBuf> = None;
        let mut reveal_largest: Option<PathBuf> = None;
        let mut delete_largest: Option<PathBuf> = None;
        SidePanel::right("an_right")
            .exact_width(340.0)
            .resizable(false)
            .frame(Frame::none())
            .show_inside(ui, |ui| {
                ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    let Some(res) = &self.result else { return };
                    theme::card_frame(ui.visuals().dark_mode).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new("TOP USAGE RANKING").size(12.0).strong().color(p.dim));
                        ui.add_space(4.0);
                        for (i, b) in res.buckets.iter().take(8).enumerate() {
                            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
                            if resp.hovered() {
                                ui.painter().rect_filled(rect, Rounding::same(8.0), p.card_hi);
                            }
                            let medal = [theme::ORANGE, Color32::from_rgb(160, 165, 180), Color32::from_rgb(190, 110, 50)]
                                .get(i)
                                .copied()
                                .unwrap_or(p.card_hi);
                            let badge = Rect::from_min_size(rect.left_top() + vec2(6.0, 10.0), vec2(24.0, 24.0));
                            ui.painter().rect_filled(badge, Rounding::same(6.0), medal);
                            ui.painter().text(badge.center(), Align2::CENTER_CENTER, format!("{}", i + 1), FontId::proportional(13.0), Color32::BLACK);
                            ui.painter().text(rect.left_top() + vec2(40.0, 6.0), Align2::LEFT_TOP, util::truncate_middle(&b.name, 22), FontId::proportional(14.0), p.text);
                            ui.painter().text(rect.left_top() + vec2(40.0, 25.0), Align2::LEFT_TOP, util::truncate_middle(&b.path.display().to_string(), 30), FontId::proportional(10.5), p.dim);
                            ui.painter().text(rect.right_center() - vec2(8.0, 0.0), Align2::RIGHT_CENTER, util::human_size(b.size), FontId::proportional(14.0), theme::ORANGE);
                            if resp.clicked() && b.is_dir {
                                scan_into = Some(b.path.clone());
                            }
                        }
                    });
                    ui.add_space(8.0);
                    theme::card_frame(ui.visuals().dark_mode).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new("FILE TYPES").size(12.0).strong().color(p.dim));
                        ui.add_space(4.0);
                        let max = res.by_cat.iter().copied().max().unwrap_or(1).max(1);
                        for i in 0..5 {
                            let c = Category::from_idx(i);
                            ui.horizontal(|ui| {
                                ui.add_sized([60.0, 18.0], egui::Label::new(c.name()));
                                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 70.0, 10.0), Sense::hover());
                                ui.painter().rect_filled(r, Rounding::same(5.0), p.border);
                                let w = r.width() * (res.by_cat[i] as f32 / max as f32);
                                ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(w, r.height())), Rounding::same(5.0), PALETTE[i]);
                                ui.label(RichText::new(util::human_size(res.by_cat[i])).size(12.0).color(p.dim));
                            });
                        }
                    });
                    ui.add_space(8.0);
                    theme::card_frame(ui.visuals().dark_mode).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new("LARGEST FILES").size(12.0).strong().color(p.dim));
                        ui.add_space(4.0);
                        for (path, size) in res.largest.iter().take(15) {
                            ui.horizontal(|ui| {
                                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                                ui.vertical(|ui| {
                                    ui.set_width(190.0);
                                    ui.label(RichText::new(util::truncate_middle(&name, 26)).size(13.0)).on_hover_text(path.display().to_string());
                                    ui.label(RichText::new(util::human_size(*size)).size(11.5).color(theme::ORANGE));
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.small_button("🗑").on_hover_text("Move to Recycle Bin").clicked() {
                                        delete_largest = Some(path.clone());
                                    }
                                    if ui.small_button("📂").on_hover_text("Show in File Explorer").clicked() {
                                        reveal_largest = Some(path.clone());
                                    }
                                });
                            });
                            ui.separator();
                        }
                    });
                });
            });

        // ---------- center: donut + treemap
        let drive = drives
            .iter()
            .filter(|d| self.root.starts_with(&d.mount))
            .max_by_key(|d| d.mount.as_os_str().len());

        ui.horizontal(|ui| {
            theme::card_frame(ui.visuals().dark_mode).show(ui, |ui| {
                ui.set_height(130.0);
                ui.horizontal(|ui| {
                    if let Some(d) = drive {
                        donut(ui, d.pct(), 62.0, 15.0);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(d.display()).strong().size(16.0));
                            ui.label(RichText::new(format!("Total  {}", util::human_size(d.total))).color(p.dim));
                            ui.label(RichText::new(format!("Used   {}", util::human_size(d.used()))).color(theme::ORANGE));
                            ui.label(RichText::new(format!("Free   {}", util::human_size(d.free))).color(accent()));
                        });
                    } else {
                        ui.label("No drive info");
                    }
                });
            });
            if let Some(res) = &self.result {
                widgets::stat_card(ui, 210.0, "📂", "Scanned folder", &util::truncate_middle(&res.root.display().to_string(), 14), &format!("{} files", res.files), theme::BLUE);
                widgets::stat_card(ui, 210.0, "📊", "Total size", &util::human_size(res.total), &format!("in {:.1}s", res.took.as_secs_f32()), theme::PURPLE);
            }
        });
        ui.add_space(8.0);

        if let Some(res) = &self.result {
            ui.label(RichText::new(format!("Space distribution — click a block to drill down ({})", res.root.display())).color(p.dim).size(12.5));
            let avail = ui.available_size();
            let (rect, resp) = ui.allocate_exact_size(avail, Sense::click());
            ui.painter().rect_filled(rect, Rounding::same(12.0), p.card);
            let inner = rect.shrink(4.0);
            let shown: Vec<(usize, f64)> = res
                .buckets
                .iter()
                .enumerate()
                .filter(|(_, b)| b.size > 0)
                .take(60)
                .map(|(i, b)| (i, b.size as f64))
                .collect();
            let tiles = squarify(&shown, inner);
            let hover_pos = resp.hover_pos();
            let mut hovered: Option<usize> = None;
            for (n, (bi, r)) in tiles.iter().enumerate() {
                let b = &res.buckets[*bi];
                let r = r.shrink(1.5);
                if r.width() < 2.0 || r.height() < 2.0 {
                    continue;
                }
                let is_h = hover_pos.map(|pp| r.contains(pp)).unwrap_or(false);
                if is_h {
                    hovered = Some(*bi);
                }
                let base = if b.is_dir { PALETTE[n % PALETTE.len()] } else { Color32::from_rgb(100, 110, 130) };
                let col = if is_h { base } else { base.linear_multiply(0.78) };
                ui.painter().rect_filled(r, Rounding::same(6.0), col);
                if r.width() > 70.0 && r.height() > 34.0 {
                    let pt = ui.painter_at(r);
                    pt.text(r.left_top() + vec2(8.0, 6.0), Align2::LEFT_TOP, util::truncate_middle(&b.name, ((r.width() - 12.0) / 7.0) as usize), FontId::proportional(13.5), Color32::WHITE);
                    pt.text(r.left_top() + vec2(8.0, 24.0), Align2::LEFT_TOP, util::human_size(b.size), FontId::proportional(11.5), Color32::from_white_alpha(200));
                }
            }
            let mut resp = resp;
            if let Some(bi) = hovered {
                let b = &res.buckets[bi];
                let pct = if res.total > 0 { b.size as f64 * 100.0 / res.total as f64 } else { 0.0 };
                resp = resp.on_hover_text(format!("{}\n{}  ({:.1}%)", b.path.display(), util::human_size(b.size), pct));
                if resp.clicked() && b.is_dir {
                    scan_into = Some(b.path.clone());
                }
            }
            if resp.secondary_clicked() {
                self.menu_target = hovered;
            }
            let target = self.menu_target.and_then(|i| res.buckets.get(i));
            resp.context_menu(|ui| {
                if let Some(b) = target {
                    if b.is_dir {
                        if ui.button("🔍  Drill into this folder").clicked() {
                            scan_into = Some(b.path.clone());
                            ui.close_menu();
                        }
                        if ui.button("📁  Open in Ashish Explorer").clicked() {
                            acts.push(Act::Navigate(b.path.clone()));
                            ui.close_menu();
                        }
                    }
                    if ui.button("🔎  Show in File Explorer").clicked() {
                        acts.push(Act::Reveal(b.path.clone()));
                        ui.close_menu();
                    }
                } else {
                    ui.label("Right-click a block");
                }
            });
        } else if self.job.is_none() {
            ui.label("Press Scan to analyze a folder or drive.");
        }

        if let Some(p) = scan_into {
            self.scan(p, ctx);
        }
        if let Some(p) = reveal_largest {
            acts.push(Act::Reveal(p));
        }
        if let Some(p) = delete_largest {
            acts.push(Act::Delete { paths: vec![p.clone()], permanent: false });
            if let Some(r) = &mut self.result {
                r.largest.retain(|(x, _)| *x != p);
            }
        }
        acts
    }
}

fn donut(ui: &mut Ui, pct: f32, radius: f32, thickness: f32) {
    let p = pal(ui.visuals().dark_mode);
    let size = (radius + thickness) * 2.0 + 6.0;
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let c = rect.center();
    let r = radius + thickness / 2.0;
    let arc = |start: f32, sweep: f32, col: Color32| {
        let n = ((sweep.abs() * 40.0) as usize).max(2);
        let pts: Vec<Pos2> = (0..=n)
            .map(|i| {
                let a = start + sweep * (i as f32 / n as f32);
                pos2(c.x + r * a.cos(), c.y + r * a.sin())
            })
            .collect();
        Shape::line(pts, Stroke::new(thickness, col))
    };
    let start = -std::f32::consts::FRAC_PI_2;
    ui.painter().add(arc(start, std::f32::consts::TAU * 0.9999, p.border));
    if pct > 0.0 {
        ui.painter().add(arc(start, std::f32::consts::TAU * pct.min(0.9999), theme::usage_color(pct)));
    }
    ui.painter().text(c - vec2(0.0, 8.0), Align2::CENTER_CENTER, format!("{:.0}%", pct * 100.0), FontId::proportional(24.0), p.text);
    ui.painter().text(c + vec2(0.0, 14.0), Align2::CENTER_CENTER, "Used", FontId::proportional(12.0), p.dim);
}

/// Squarified treemap layout. `items` = (id, value); values must be > 0.
pub fn squarify(items: &[(usize, f64)], rect: Rect) -> Vec<(usize, Rect)> {
    let total: f64 = items.iter().map(|i| i.1).sum();
    if total <= 0.0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return Vec::new();
    }
    let area = (rect.width() * rect.height()) as f64;
    let areas: Vec<(usize, f32)> = items.iter().map(|(id, v)| (*id, (v / total * area) as f32)).collect();
    let worst = |row: &[(usize, f32)], side: f32| -> f32 {
        let s: f32 = row.iter().map(|r| r.1).sum();
        let mx = row.iter().map(|r| r.1).fold(f32::MIN, f32::max);
        let mn = row.iter().map(|r| r.1).fold(f32::MAX, f32::min);
        ((side * side * mx) / (s * s)).max((s * s) / (side * side * mn.max(0.0001)))
    };
    let mut out = Vec::new();
    let mut rest = &areas[..];
    let mut r = rect;
    while !rest.is_empty() {
        if r.width() <= 0.5 || r.height() <= 0.5 {
            break;
        }
        let side = r.width().min(r.height());
        let mut end = 1;
        let mut best = worst(&rest[..1], side);
        while end < rest.len() {
            let w = worst(&rest[..end + 1], side);
            if w <= best {
                best = w;
                end += 1;
            } else {
                break;
            }
        }
        let row = &rest[..end];
        let sum: f32 = row.iter().map(|x| x.1).sum();
        if r.width() >= r.height() {
            let w = (sum / r.height()).min(r.width());
            let mut y = r.top();
            for (id, a) in row {
                let h = a / w.max(0.0001);
                out.push((*id, Rect::from_min_size(pos2(r.left(), y), vec2(w, h))));
                y += h;
            }
            r.min.x += w;
        } else {
            let h = (sum / r.width()).min(r.height());
            let mut x = r.left();
            for (id, a) in row {
                let w = a / h.max(0.0001);
                out.push((*id, Rect::from_min_size(pos2(x, r.top()), vec2(w, h))));
                x += w;
            }
            r.min.y += h;
        }
        rest = &rest[end..];
    }
    out
}
