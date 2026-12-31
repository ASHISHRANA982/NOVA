//! Compact, persistent file index shared by Smart Search and Library.
//! Built once per drive (2 low-priority threads), then loaded from a cache file.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::fsops::{self, DriveInfo};

#[derive(Clone, Copy)]
pub struct Entry {
    pub name_off: u32,
    pub name_len: u16,
    pub dir: u32,
    pub size: u64,
    pub modified: u32,
    pub is_dir: bool,
}

#[derive(Clone, Copy)]
pub struct DirMeta {
    pub drv: u8,
    pub junk: bool,
}

#[derive(Clone)]
pub struct Root {
    pub mount: String,
    pub fp: String,
}

pub struct Index {
    pub arena: Vec<u8>,
    pub dirs: Vec<Box<str>>,
    pub dir_meta: Vec<DirMeta>,
    pub entries: Vec<Entry>,
    pub roots: Vec<Root>,
    pub built_at: i64,
}

impl Index {
    pub fn empty() -> Index {
        Index { arena: Vec::new(), dirs: Vec::new(), dir_meta: Vec::new(), entries: Vec::new(), roots: Vec::new(), built_at: 0 }
    }
    pub fn name(&self, e: &Entry) -> &str {
        let a = e.name_off as usize;
        std::str::from_utf8(&self.arena[a..a + e.name_len as usize]).unwrap_or("")
    }
    pub fn dir(&self, e: &Entry) -> &str {
        &self.dirs[e.dir as usize]
    }
    pub fn full_path(&self, e: &Entry) -> PathBuf {
        Path::new(self.dir(e)).join(self.name(e))
    }
    fn append(&mut self, mut p: Index, root: Root) {
        let doff = self.dirs.len() as u32;
        let aoff = self.arena.len() as u32;
        for e in &mut p.entries {
            e.dir += doff;
            e.name_off += aoff;
        }
        self.dirs.extend(p.dirs);
        self.dir_meta.extend(p.dir_meta);
        self.arena.extend(p.arena);
        self.entries.extend(p.entries);
        self.roots.push(root);
        self.built_at = chrono::Local::now().timestamp();
    }
}

fn is_junk(dir: &str) -> bool {
    let l = dir.to_lowercase().replace('/', "\\");
    ["\\windows", "\\program files", "\\program files (x86)", "\\programdata", "\\appdata", "\\$recycle.bin", "\\system volume information", "\\node_modules", "\\.git"]
        .iter()
        .any(|k| l.contains(&format!("{k}\\")) || l.ends_with(k))
}

fn scan_drive(mount: &Path, drv: u8, cancel: &AtomicBool, count: &AtomicUsize, skip: &[PathBuf], ctx: &egui::Context) -> Index {
    let dirs: Mutex<(Vec<Box<str>>, Vec<DirMeta>)> = Mutex::new((Vec::new(), Vec::new()));
    let chunks: Mutex<Vec<(Vec<u8>, Vec<Entry>)>> = Mutex::new(Vec::new());
    let skipf = |d: &Path| skip.iter().any(|v| d == v.as_path());
    fsops::par_walk_skip(mount, cancel, &skipf, &|dir, chunk| {
        let ds = dir.to_string_lossy().into_owned();
        let junk = is_junk(&ds);
        let id = {
            let mut d = dirs.lock().unwrap();
            d.0.push(ds.into_boxed_str());
            d.1.push(DirMeta { drv, junk });
            (d.0.len() - 1) as u32
        };
        let n = chunk.len();
        let mut arena = Vec::with_capacity(n * 16);
        let mut entries = Vec::with_capacity(n);
        for w in chunk {
            let off = arena.len() as u32;
            let nb = w.name.as_bytes();
            let len = nb.len().min(u16::MAX as usize);
            arena.extend_from_slice(&nb[..len]);
            entries.push(Entry { name_off: off, name_len: len as u16, dir: id, size: w.size, modified: w.modified.clamp(0, u32::MAX as i64) as u32, is_dir: w.is_dir });
        }
        chunks.lock().unwrap().push((arena, entries));
        let before = count.fetch_add(n, Relaxed);
        if before / 100_000 != (before + n) / 100_000 {
            ctx.request_repaint();
        }
    });
    let (dirs_v, meta_v) = dirs.into_inner().unwrap();
    let chunks = chunks.into_inner().unwrap();
    let total: usize = chunks.iter().map(|c| c.1.len()).sum();
    let abytes: usize = chunks.iter().map(|c| c.0.len()).sum();
    let mut arena = Vec::with_capacity(abytes);
    let mut entries = Vec::with_capacity(total);
    for (a, mut es) in chunks {
        let base = arena.len() as u32;
        arena.extend_from_slice(&a);
        for e in &mut es {
            e.name_off += base;
        }
        entries.extend(es);
    }
    Index { arena, dirs: dirs_v, dir_meta: meta_v, entries, roots: Vec::new(), built_at: 0 }
}

// ------------------------------------------------------------------ cache file

fn cache_path() -> PathBuf {
    dirs::data_local_dir().unwrap_or_default().join("AshishExplorer").join("index_v1.bin")
}

fn put_str(b: &mut Vec<u8>, s: &str) {
    b.extend_from_slice(&(s.len() as u32).to_le_bytes());
    b.extend_from_slice(s.as_bytes());
}

fn save_cache(ix: &Index) {
    let mut b: Vec<u8> = Vec::with_capacity(ix.arena.len() + ix.entries.len() * 23 + 1024);
    b.extend_from_slice(b"AEIX1");
    b.extend_from_slice(&ix.built_at.to_le_bytes());
    b.extend_from_slice(&(ix.roots.len() as u32).to_le_bytes());
    for r in &ix.roots {
        put_str(&mut b, &r.mount);
        put_str(&mut b, &r.fp);
    }
    b.extend_from_slice(&(ix.dirs.len() as u32).to_le_bytes());
    for (d, m) in ix.dirs.iter().zip(&ix.dir_meta) {
        put_str(&mut b, d);
        b.push(m.drv);
        b.push(m.junk as u8);
    }
    b.extend_from_slice(&(ix.arena.len() as u64).to_le_bytes());
    b.extend_from_slice(&ix.arena);
    b.extend_from_slice(&(ix.entries.len() as u32).to_le_bytes());
    for e in &ix.entries {
        b.extend_from_slice(&e.name_off.to_le_bytes());
        b.extend_from_slice(&e.name_len.to_le_bytes());
        b.extend_from_slice(&e.dir.to_le_bytes());
        b.extend_from_slice(&e.size.to_le_bytes());
        b.extend_from_slice(&e.modified.to_le_bytes());
        b.push(e.is_dir as u8);
    }
    let p = cache_path();
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(p, b);
}

struct Rd<'a> {
    b: &'a [u8],
    p: usize,
}
impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.p..self.p + n)?;
        self.p += n;
        Some(s)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn s(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        Some(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
}

fn load_cache() -> Option<Index> {
    let data = std::fs::read(cache_path()).ok()?;
    let mut r = Rd { b: &data, p: 0 };
    if r.take(5)? != b"AEIX1" {
        return None;
    }
    let built_at = i64::from_le_bytes(r.take(8)?.try_into().ok()?);
    let nr = r.u32()?;
    let mut roots = Vec::new();
    for _ in 0..nr {
        roots.push(Root { mount: r.s()?, fp: r.s()? });
    }
    let nd = r.u32()?;
    let mut dirs = Vec::with_capacity(nd as usize);
    let mut dir_meta = Vec::with_capacity(nd as usize);
    for _ in 0..nd {
        dirs.push(r.s()?.into_boxed_str());
        let drv = r.u8()?;
        let junk = r.u8()? == 1;
        dir_meta.push(DirMeta { drv, junk });
    }
    let al = r.u64()? as usize;
    let arena = r.take(al)?.to_vec();
    let ne = r.u32()?;
    let mut entries = Vec::with_capacity(ne as usize);
    for _ in 0..ne {
        entries.push(Entry { name_off: r.u32()?, name_len: r.u16()?, dir: r.u32()?, size: r.u64()?, modified: r.u32()?, is_dir: r.u8()? == 1 });
    }
    Some(Index { arena, dirs, dir_meta, entries, roots, built_at })
}

// ------------------------------------------------------------------ hub

struct IJob {
    rx: Receiver<Index>,
    count: Arc<AtomicUsize>,
    cancel: Arc<AtomicBool>,
    started: Instant,
    label: String,
}

pub struct IndexHub {
    pub index: Option<Arc<Index>>,
    pub generation: u64,
    pub started: bool,
    job: Option<IJob>,
}

impl IndexHub {
    pub fn new() -> Self {
        IndexHub { index: None, generation: 0, started: false, job: None }
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// (items found, seconds, label)
    pub fn progress(&self) -> Option<(usize, f32, String)> {
        self.job.as_ref().map(|j| (j.count.load(Relaxed), j.started.elapsed().as_secs_f32(), j.label.clone()))
    }

    pub fn cancel(&self) {
        if let Some(j) = &self.job {
            j.cancel.store(true, Relaxed);
        }
    }

    /// Loads the cache and scans only drives that are not in it yet.
    /// `force` rebuilds everything.
    pub fn start(&mut self, drives: &[DriveInfo], skip: Vec<PathBuf>, force: bool, ctx: &egui::Context) {
        if self.job.is_some() {
            return;
        }
        self.started = true;
        let list: Vec<(PathBuf, String)> = drives.iter().map(|d| (d.mount.clone(), format!("{}|{}", d.label, d.total))).collect();
        let (tx, rx) = channel();
        let count = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (c2, k2, ctx2) = (count.clone(), cancel.clone(), ctx.clone());
        std::thread::spawn(move || {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().ok();
            let mut idx = if force { Index::empty() } else { load_cache().unwrap_or_else(Index::empty) };
            let mut changed = force;
            for (mount, fp) in &list {
                let ms = mount.to_string_lossy().into_owned();
                if idx.roots.iter().any(|r| r.mount == ms && r.fp == *fp) {
                    continue;
                }
                if idx.roots.len() >= 250 {
                    break;
                }
                let drv = idx.roots.len() as u8;
                let part = match &pool {
                    Some(p) => p.install(|| scan_drive(mount, drv, &k2, &c2, &skip, &ctx2)),
                    None => scan_drive(mount, drv, &k2, &c2, &skip, &ctx2),
                };
                if k2.load(Relaxed) {
                    break;
                }
                idx.append(part, Root { mount: ms, fp: fp.clone() });
                changed = true;
            }
            if changed && !k2.load(Relaxed) {
                save_cache(&idx);
            }
            let _ = tx.send(idx);
            ctx2.request_repaint();
        });
        self.job = Some(IJob {
            rx,
            count,
            cancel,
            started: Instant::now(),
            label: if force { "Rescanning all drives".into() } else { "Preparing index".into() },
        });
    }

    pub fn poll(&mut self) {
        let r = self.job.as_ref().map(|j| j.rx.try_recv());
        match r {
            Some(Ok(ix)) => {
                self.index = Some(Arc::new(ix));
                self.generation += 1;
                self.job = None;
            }
            Some(Err(TryRecvError::Disconnected)) => self.job = None,
            _ => {}
        }
    }
}
