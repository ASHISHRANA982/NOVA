use rayon::prelude::*;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use crate::util;

// ---------------------------------------------------------------- listing

#[derive(Clone)]
pub struct FileItem {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub ext: String,
    pub hidden: bool,
}

#[cfg(windows)]
fn is_hidden(_name: &str, meta: Option<&fs::Metadata>) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.map(|m| m.file_attributes() & 0x6 != 0).unwrap_or(false)
}

#[cfg(not(windows))]
fn is_hidden(name: &str, _meta: Option<&fs::Metadata>) -> bool {
    name.starts_with('.')
}

pub fn list_dir(dir: &Path, show_hidden: bool) -> io::Result<Vec<FileItem>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let Ok(entry) = entry else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        let meta = entry.metadata().ok();
        let mut is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
        if let Some(m) = &meta {
            if m.file_type().is_symlink() {
                if let Ok(r) = fs::metadata(entry.path()) {
                    is_dir = r.is_dir();
                }
            }
        }
        let hidden = is_hidden(&name, meta.as_ref());
        if hidden && !show_hidden {
            continue;
        }
        let size = if is_dir { 0 } else { meta.as_ref().map(|m| m.len()).unwrap_or(0) };
        let ext = if is_dir { String::new() } else { util::ext_of(&name) };
        out.push(FileItem {
            path: entry.path(),
            modified: meta.as_ref().and_then(|m| m.modified().ok()),
            name,
            is_dir,
            size,
            ext,
            hidden,
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------- parallel walker

pub struct WalkItem {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: i64,
}

/// Walks a directory tree in parallel. `sink` is called once per directory with
/// that directory's entries. Symlinks / junctions are not followed.
pub fn par_walk(root: &Path, cancel: &AtomicBool, sink: &(dyn Fn(&Path, Vec<WalkItem>) + Sync)) {
    if cancel.load(Relaxed) {
        return;
    }
    let Ok(rd) = fs::read_dir(root) else { return };
    let mut chunk = Vec::new();
    let mut subdirs: Vec<PathBuf> = Vec::new();
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let (size, modified) = match e.metadata() {
            Ok(m) => (m.len(), m.modified().ok().map(util::secs).unwrap_or(0)),
            Err(_) => (0, 0),
        };
        let is_dir = ft.is_dir();
        if is_dir {
            subdirs.push(e.path());
        }
        chunk.push(WalkItem {
            name: e.file_name().to_string_lossy().into_owned(),
            is_dir,
            size: if is_dir { 0 } else { size },
            modified,
        });
    }
    sink(root, chunk);
    subdirs.par_iter().for_each(|d| par_walk(d, cancel, sink));
}

/// (total bytes, file count) of a directory tree.
pub fn dir_size_count(root: &Path, cancel: &AtomicBool) -> (u64, u64) {
    let size = AtomicU64::new(0);
    let count = AtomicU64::new(0);
    par_walk(root, cancel, &|_d, chunk| {
        for w in &chunk {
            if !w.is_dir {
                size.fetch_add(w.size, Relaxed);
                count.fetch_add(1, Relaxed);
            }
        }
    });
    (size.load(Relaxed), count.load(Relaxed))
}

// ---------------------------------------------------------------- drives & places

#[derive(Clone)]
pub struct DriveInfo {
    pub mount: PathBuf,
    pub label: String,
    pub fs: String,
    pub total: u64,
    pub free: u64,
}

impl DriveInfo {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }
    pub fn pct(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.used() as f64 / self.total as f64) as f32
        }
    }
    pub fn short(&self) -> String {
        self.mount.display().to_string().trim_end_matches('\\').to_string()
    }
    pub fn display(&self) -> String {
        let l = if self.label.is_empty() { "Local Disk" } else { &self.label };
        format!("{} ({})", l, self.short())
    }
}

pub fn drives() -> Vec<DriveInfo> {
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let mut v: Vec<DriveInfo> = disks
        .iter()
        .filter(|d| d.total_space() > 0)
        .map(|d| DriveInfo {
            mount: d.mount_point().to_path_buf(),
            label: d.name().to_string_lossy().into_owned(),
            fs: d.file_system().to_string_lossy().into_owned(),
            total: d.total_space(),
            free: d.available_space(),
        })
        .collect();
    v.sort_by(|a, b| a.mount.cmp(&b.mount));
    v.dedup_by(|a, b| a.mount == b.mount);
    v
}

type Place = (&'static str, &'static str, PathBuf);

fn push_place(v: &mut Vec<Place>, icon: &'static str, name: &'static str, p: Option<PathBuf>) {
    if let Some(p) = p {
        if p.is_dir() {
            v.push((icon, name, p));
        }
    }
}

pub fn quick_places() -> Vec<Place> {
    let mut v = Vec::new();
    push_place(&mut v, "🏠", "Home", dirs::home_dir());
    push_place(&mut v, "🖥", "Desktop", dirs::desktop_dir());
    push_place(&mut v, "📄", "Documents", dirs::document_dir());
    push_place(&mut v, "⬇", "Downloads", dirs::download_dir());
    push_place(&mut v, "🖼", "Pictures", dirs::picture_dir());
    push_place(&mut v, "🎵", "Music", dirs::audio_dir());
    push_place(&mut v, "🎬", "Videos", dirs::video_dir());
    v
}

// ---------------------------------------------------------------- opening things

pub fn open_path(p: &Path) {
    let _ = open::that_detached(p);
}

#[cfg(windows)]
pub fn reveal(p: &Path) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("explorer")
        .raw_arg(format!("/select,\"{}\"", p.display()))
        .spawn();
}

#[cfg(not(windows))]
pub fn reveal(p: &Path) {
    if let Some(parent) = p.parent() {
        let _ = open::that_detached(parent);
    }
}

#[cfg(windows)]
pub fn open_terminal(dir: &Path) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "powershell", "-NoExit"])
        .current_dir(dir)
        .creation_flags(0x0800_0000)
        .spawn();
}

#[cfg(not(windows))]
pub fn open_terminal(_dir: &Path) {}

// ---------------------------------------------------------------- create / rename / delete

pub fn create_folder(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let p = dir.join(name);
    if p.exists() {
        return Err(format!("'{}' already exists.", name));
    }
    fs::create_dir(&p).map_err(|e| e.to_string())?;
    Ok(p)
}

pub fn create_file(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let p = dir.join(name);
    if p.exists() {
        return Err(format!("'{}' already exists.", name));
    }
    fs::File::create(&p).map_err(|e| e.to_string())?;
    Ok(p)
}

pub fn rename(path: &Path, new_name: &str) -> Result<PathBuf, String> {
    let target = path.parent().unwrap_or(Path::new("")).join(new_name);
    if target.exists() && target != path {
        return Err(format!("'{}' already exists.", new_name));
    }
    fs::rename(path, &target).map_err(|e| e.to_string())?;
    Ok(target)
}

pub fn trash_paths(paths: &[PathBuf]) -> Result<(), String> {
    trash::delete_all(paths).map_err(|e| e.to_string())
}

pub fn delete_permanent(paths: &[PathBuf]) -> Result<(), String> {
    let mut errors = Vec::new();
    for p in paths {
        let r = if p.is_dir() {
            fs::remove_dir_all(p)
        } else {
            fs::remove_file(p).or_else(|_| {
                if let Ok(m) = fs::metadata(p) {
                    let mut perm = m.permissions();
                    perm.set_readonly(false);
                    let _ = fs::set_permissions(p, perm);
                }
                fs::remove_file(p)
            })
        };
        if let Err(e) = r {
            errors.push(format!("{}: {}", p.display(), e));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

// ---------------------------------------------------------------- copy / move jobs

pub struct Job {
    pub label: String,
    pub done: Arc<AtomicU64>,
    pub total: Arc<AtomicU64>,
    pub finished: Arc<AtomicBool>,
    pub cancel: Arc<AtomicBool>,
    pub error: Arc<Mutex<Option<String>>>,
}

pub fn unique_name(dir: &Path, name: &str, is_dir: bool) -> PathBuf {
    let (stem, ext) = if is_dir {
        (name.to_string(), String::new())
    } else {
        match name.rfind('.') {
            Some(i) if i > 0 => (name[..i].to_string(), name[i..].to_string()),
            _ => (name.to_string(), String::new()),
        }
    };
    let mut n = 1;
    loop {
        let cand = if n == 1 {
            format!("{stem} - Copy{ext}")
        } else {
            format!("{stem} - Copy ({n}){ext}")
        };
        let p = dir.join(cand);
        if !p.exists() {
            return p;
        }
        n += 1;
    }
}

fn copy_file(src: &Path, dst: &Path, done: &AtomicU64, cancel: &AtomicBool) -> io::Result<()> {
    let mut r = fs::File::open(src)?;
    let mut w = fs::File::create(dst)?;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if cancel.load(Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
        }
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        w.write_all(&buf[..n])?;
        done.fetch_add(n as u64, Relaxed);
    }
    if let Ok(m) = fs::metadata(src) {
        if let Ok(t) = m.modified() {
            let _ = w.set_modified(t);
        }
        let _ = fs::set_permissions(dst, m.permissions());
    }
    Ok(())
}

fn copy_recursive(src: &Path, dst: &Path, done: &AtomicU64, cancel: &AtomicBool) -> io::Result<()> {
    if src.is_dir() {
        fs::create_dir_all(dst)?;
        for e in fs::read_dir(src)? {
            let e = e?;
            copy_recursive(&e.path(), &dst.join(e.file_name()), done, cancel)?;
        }
        Ok(())
    } else {
        copy_file(src, dst, done, cancel)
    }
}

pub fn spawn_paste(sources: Vec<PathBuf>, dest: PathBuf, cut: bool) -> Job {
    let job = Job {
        label: format!("{} {} item(s)", if cut { "Moving" } else { "Copying" }, sources.len()),
        done: Arc::new(AtomicU64::new(0)),
        total: Arc::new(AtomicU64::new(1)),
        finished: Arc::new(AtomicBool::new(false)),
        cancel: Arc::new(AtomicBool::new(false)),
        error: Arc::new(Mutex::new(None)),
    };
    let (done, total, finished, cancel, error) = (
        job.done.clone(),
        job.total.clone(),
        job.finished.clone(),
        job.cancel.clone(),
        job.error.clone(),
    );
    std::thread::spawn(move || {
        // total bytes
        let mut t = 0u64;
        for s in &sources {
            if s.is_dir() {
                t += dir_size_count(s, &cancel).0;
            } else {
                t += fs::metadata(s).map(|m| m.len()).unwrap_or(0);
            }
        }
        total.store(t.max(1), Relaxed);

        let mut errs: Vec<String> = Vec::new();
        for src in &sources {
            let Some(name) = src.file_name() else { continue };
            let name_s = name.to_string_lossy().into_owned();
            let is_dir = src.is_dir();
            let mut target = dest.join(name);
            if target == *src {
                if cut {
                    continue;
                }
                target = unique_name(&dest, &name_s, is_dir);
            } else if target.exists() {
                target = unique_name(&dest, &name_s, is_dir);
            }
            if is_dir && target.starts_with(src) {
                errs.push(format!("Cannot copy '{}' into itself.", src.display()));
                continue;
            }
            if cut {
                if fs::rename(src, &target).is_ok() {
                    continue;
                }
                match copy_recursive(src, &target, &done, &cancel) {
                    Ok(()) => {
                        let _ = if is_dir { fs::remove_dir_all(src) } else { fs::remove_file(src) };
                    }
                    Err(e) => errs.push(format!("{}: {}", src.display(), e)),
                }
            } else if let Err(e) = copy_recursive(src, &target, &done, &cancel) {
                errs.push(format!("{}: {}", src.display(), e));
            }
        }
        if !errs.is_empty() {
            *error.lock().unwrap() = Some(errs.join("\n"));
        }
        finished.store(true, Relaxed);
    });
    job
}

// ---------------------------------------------------------------- properties

pub struct Props {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub size: Arc<AtomicU64>,
    pub count: Arc<AtomicU64>,
    pub done: Arc<AtomicBool>,
    pub created: Option<SystemTime>,
    pub modified: Option<SystemTime>,
    pub accessed: Option<SystemTime>,
    pub readonly: bool,
}

pub fn props_for(path: &Path) -> Props {
    let meta = fs::metadata(path).ok();
    let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
    let size = Arc::new(AtomicU64::new(meta.as_ref().map(|m| if is_dir { 0 } else { m.len() }).unwrap_or(0)));
    let count = Arc::new(AtomicU64::new(0));
    let done = Arc::new(AtomicBool::new(!is_dir));
    if is_dir {
        let (s, c, d, p) = (size.clone(), count.clone(), done.clone(), path.to_path_buf());
        std::thread::spawn(move || {
            let (sz, n) = dir_size_count(&p, &AtomicBool::new(false));
            s.store(sz, Relaxed);
            c.store(n, Relaxed);
            d.store(true, Relaxed);
        });
    }
    Props {
        path: path.to_path_buf(),
        name: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string()),
        is_dir,
        size,
        count,
        done,
        created: meta.as_ref().and_then(|m| m.created().ok()),
        modified: meta.as_ref().and_then(|m| m.modified().ok()),
        accessed: meta.as_ref().and_then(|m| m.accessed().ok()),
        readonly: meta.map(|m| m.permissions().readonly()).unwrap_or(false),
    }
}
