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
    pub depth: u8,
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
            depth: 0,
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
    par_walk_skip(root, cancel, &|_| false, sink)
}

/// Same as `par_walk`, but `skip(dir)` returning true prunes that directory.
pub fn par_walk_skip(
    root: &Path,
    cancel: &AtomicBool,
    skip: &(dyn Fn(&Path) -> bool + Sync),
    sink: &(dyn Fn(&Path, Vec<WalkItem>) + Sync),
) {
    if cancel.load(Relaxed) || skip(root) {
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
    subdirs.par_iter().for_each(|d| par_walk_skip(d, cancel, skip, sink));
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

pub fn quick_places(default_drive: &Option<PathBuf>) -> Vec<Place> {
    let mut v = Vec::new();
    if let Some(d) = default_drive {
        push_place(&mut v, "💾", "Drive", Some(d.clone()));
        push_place(&mut v, "⬇", "Downloads", Some(d.join("Downloads")));
        push_place(&mut v, "📄", "Documents", Some(d.join("Documents")));
        push_place(&mut v, "🖼", "Pictures", Some(d.join("Pictures")));
        push_place(&mut v, "🎬", "Videos", Some(d.join("Videos")));
        push_place(&mut v, "🎵", "Music", Some(d.join("Music")));
        push_place(&mut v, "🖥", "Desktop", Some(d.join("Desktop")));
        if v.len() > 1 {
            return v;
        }
        v.clear();
    }
    push_place(&mut v, "🏠", "Home", dirs::home_dir());
    push_place(&mut v, "🖥", "Desktop", dirs::desktop_dir());
    push_place(&mut v, "📄", "Documents", dirs::document_dir());
    push_place(&mut v, "⬇", "Downloads", dirs::download_dir());
    push_place(&mut v, "🖼", "Pictures", dirs::picture_dir());
    push_place(&mut v, "🎵", "Music", dirs::audio_dir());
    push_place(&mut v, "🎬", "Videos", dirs::video_dir());
    v
}

/// Sub-folders of a drive/folder (used for the start page of the default drive).
pub fn top_folders(dir: &Path, max: usize) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
                .filter(|e| !is_hidden(&e.file_name().to_string_lossy(), e.metadata().ok().as_ref()))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v.truncate(max);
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Term {
    Cmd,
    PowerShell,
    WindowsTerminal,
}

#[cfg(windows)]
pub fn open_terminal(dir: &Path, t: Term) {
    use std::os::windows::process::CommandExt;
    let dir = if dir.is_dir() { dir.to_path_buf() } else { dir.parent().map(|p| p.to_path_buf()).unwrap_or_default() };
    let mut c = std::process::Command::new("cmd");
    match t {
        Term::Cmd => c.args(["/C", "start", "cmd", "/K"]),
        Term::PowerShell => c.args(["/C", "start", "powershell", "-NoExit"]),
        Term::WindowsTerminal => c.args(["/C", "start", "wt.exe", "-d", &dir.display().to_string()]),
    };
    let _ = c.current_dir(&dir).creation_flags(0x0800_0000).spawn();
}

#[cfg(not(windows))]
pub fn open_terminal(_dir: &Path, _t: Term) {}

/// Known apps that exist on this PC (for the "Open with" menu).
pub fn open_with_apps() -> Vec<(String, PathBuf)> {
    let env = |n: &str| std::env::var(n).unwrap_or_default();
    let (pf, pf86, local) = (env("ProgramFiles"), env("ProgramFiles(x86)"), env("LOCALAPPDATA"));
    let cands: Vec<(&str, Vec<String>)> = vec![
        ("Google Chrome", vec![format!("{pf}\\Google\\Chrome\\Application\\chrome.exe"), format!("{pf86}\\Google\\Chrome\\Application\\chrome.exe"), format!("{local}\\Google\\Chrome\\Application\\chrome.exe")]),
        ("Microsoft Edge", vec![format!("{pf86}\\Microsoft\\Edge\\Application\\msedge.exe"), format!("{pf}\\Microsoft\\Edge\\Application\\msedge.exe")]),
        ("Firefox", vec![format!("{pf}\\Mozilla Firefox\\firefox.exe")]),
        ("VLC media player", vec![format!("{pf}\\VideoLAN\\VLC\\vlc.exe"), format!("{pf86}\\VideoLAN\\VLC\\vlc.exe")]),
        ("VS Code", vec![format!("{local}\\Programs\\Microsoft VS Code\\Code.exe"), format!("{pf}\\Microsoft VS Code\\Code.exe")]),
        ("Notepad++", vec![format!("{pf}\\Notepad++\\notepad++.exe"), format!("{pf86}\\Notepad++\\notepad++.exe")]),
        ("Word", vec![format!("{pf}\\Microsoft Office\\root\\Office16\\WINWORD.EXE"), format!("{pf86}\\Microsoft Office\\root\\Office16\\WINWORD.EXE"), format!("{pf}\\Microsoft Office\\Office16\\WINWORD.EXE")]),
        ("Excel", vec![format!("{pf}\\Microsoft Office\\root\\Office16\\EXCEL.EXE"), format!("{pf86}\\Microsoft Office\\root\\Office16\\EXCEL.EXE")]),
        ("PowerPoint", vec![format!("{pf}\\Microsoft Office\\root\\Office16\\POWERPNT.EXE"), format!("{pf86}\\Microsoft Office\\root\\Office16\\POWERPNT.EXE")]),
        ("LibreOffice", vec![format!("{pf}\\LibreOffice\\program\\soffice.exe")]),
        ("WordPad", vec![format!("{pf}\\Windows NT\\Accessories\\wordpad.exe")]),
        ("Adobe Acrobat", vec![format!("{pf}\\Adobe\\Acrobat DC\\Acrobat\\Acrobat.exe"), format!("{pf86}\\Adobe\\Acrobat Reader DC\\Reader\\AcroRd32.exe")]),
    ];
    let mut v = Vec::new();
    for (name, paths) in cands {
        if let Some(p) = paths.into_iter().map(PathBuf::from).find(|p| p.exists()) {
            v.push((name.to_string(), p));
        }
    }
    let win = env("SystemRoot");
    if !win.is_empty() {
        v.push(("Notepad".into(), PathBuf::from(format!("{win}\\System32\\notepad.exe"))));
        v.push(("Paint".into(), PathBuf::from(format!("{win}\\System32\\mspaint.exe"))));
    }
    v
}

pub fn open_with(file: &Path, app: &Path) {
    let _ = std::process::Command::new(app).arg(file).spawn();
}

/// Windows "How do you want to open this file?" chooser.
#[cfg(windows)]
pub fn open_with_chooser(file: &Path) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("rundll32.exe")
        .raw_arg(format!("shell32.dll,OpenAs_RunDLL \"{}\"", file.display()))
        .spawn();
}
#[cfg(not(windows))]
pub fn open_with_chooser(file: &Path) {
    open_path(file);
}

pub fn new_window(path: &Path) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg(path).spawn();
    }
}

/// Phones / cameras connected over USB (MTP). They have no drive letter.
#[cfg(any())]
pub fn portable_devices_old() -> Vec<String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", "Get-PnpDevice -Class WPD -PresentOnly -ErrorAction SilentlyContinue | Select-Object -ExpandProperty FriendlyName"])
        .creation_flags(0x0800_0000)
        .output();
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout)
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect(),
        Err(_) => Vec::new(),
    }
}
pub fn portable_devices() -> Vec<String> {
    crate::mtp::devices()
}

/// Opens Windows' own "This PC" where phones can be browsed.
#[allow(dead_code)]
pub fn open_this_pc_in_windows() {
    let _ = std::process::Command::new("explorer").arg("shell:MyComputerFolder").spawn();
}

#[cfg(windows)]
pub fn set_hidden_system(p: &Path) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("attrib")
        .args(["+h", "+s"])
        .arg(p)
        .creation_flags(0x0800_0000)
        .status();
}
#[cfg(not(windows))]
pub fn set_hidden_system(_p: &Path) {}

#[cfg(windows)]
pub fn clear_hidden_system(p: &Path) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("attrib")
        .args(["-h", "-s"])
        .arg(p)
        .creation_flags(0x0800_0000)
        .status();
}
#[cfg(not(windows))]
pub fn clear_hidden_system(_p: &Path) {}

#[cfg(windows)]
pub fn create_desktop_shortcut() -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let script = format!(
        "$d=[Environment]::GetFolderPath('Desktop'); $s=(New-Object -ComObject WScript.Shell).CreateShortcut(\"$d\\Ashish Explorer.lnk\"); $s.TargetPath='{0}'; $s.IconLocation='{0},0'; $s.Save()",
        exe.display()
    );
    let st = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .creation_flags(0x0800_0000)
        .status()
        .map_err(|e| e.to_string())?;
    if st.success() { Ok(()) } else { Err("Could not create the shortcut".into()) }
}
#[cfg(not(windows))]
pub fn create_desktop_shortcut() -> Result<(), String> {
    Err("Only available on Windows".into())
}

/// Restore items from the Recycle Bin by their original paths (undo of delete).
pub fn restore_from_trash(paths: &[PathBuf]) -> Result<(), String> {
    let items = trash::os_limited::list().map_err(|e| e.to_string())?;
    let mut pick = Vec::new();
    for p in paths {
        let mut m: Vec<_> = items.iter().filter(|i| i.original_path() == *p).collect();
        m.sort_by_key(|i| i.time_deleted);
        if let Some(last) = m.last() {
            pick.push((*last).clone());
        }
    }
    if pick.is_empty() {
        return Err("Items were not found in the Recycle Bin.".into());
    }
    trash::os_limited::restore_all(pick).map_err(|e| e.to_string())
}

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
    pub moves: Arc<Mutex<Vec<(PathBuf, PathBuf)>>>,
    pub cut: bool,
}

#[derive(Clone)]
pub struct JobHandles {
    pub done: Arc<AtomicU64>,
    pub total: Arc<AtomicU64>,
    pub finished: Arc<AtomicBool>,
    pub cancel: Arc<AtomicBool>,
    pub error: Arc<Mutex<Option<String>>>,
    pub moves: Arc<Mutex<Vec<(PathBuf, PathBuf)>>>,
}

impl Job {
    pub fn new(label: String) -> Job {
        Job {
            label,
            done: Arc::new(AtomicU64::new(0)),
            total: Arc::new(AtomicU64::new(1)),
            finished: Arc::new(AtomicBool::new(false)),
            cancel: Arc::new(AtomicBool::new(false)),
            error: Arc::new(Mutex::new(None)),
            moves: Arc::new(Mutex::new(Vec::new())),
            cut: false,
        }
    }
    pub fn handles(&self) -> JobHandles {
        JobHandles {
            done: self.done.clone(),
            total: self.total.clone(),
            finished: self.finished.clone(),
            cancel: self.cancel.clone(),
            error: self.error.clone(),
            moves: self.moves.clone(),
        }
    }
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
    let mut job = Job::new(format!("{} {} item(s)", if cut { "Moving" } else { "Copying" }, sources.len()));
    job.cut = cut;
    let h = job.handles();
    std::thread::spawn(move || {
        let mut t = 0u64;
        for s in &sources {
            if s.is_dir() {
                t += dir_size_count(s, &h.cancel).0;
            } else {
                t += fs::metadata(s).map(|m| m.len()).unwrap_or(0);
            }
        }
        h.total.store(t.max(1), Relaxed);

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
            let ok = if cut {
                if fs::rename(src, &target).is_ok() {
                    true
                } else {
                    match copy_recursive(src, &target, &h.done, &h.cancel) {
                        Ok(()) => {
                            let _ = if is_dir { fs::remove_dir_all(src) } else { fs::remove_file(src) };
                            true
                        }
                        Err(e) => {
                            errs.push(format!("{}: {}", src.display(), e));
                            false
                        }
                    }
                }
            } else {
                match copy_recursive(src, &target, &h.done, &h.cancel) {
                    Ok(()) => true,
                    Err(e) => {
                        errs.push(format!("{}: {}", src.display(), e));
                        false
                    }
                }
            };
            if ok {
                h.moves.lock().unwrap().push((src.clone(), target));
            }
        }
        if !errs.is_empty() {
            *h.error.lock().unwrap() = Some(errs.join("\n"));
        }
        h.finished.store(true, Relaxed);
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

// ---------------------------------------------------------------- vault locking (NTFS permissions)

#[cfg(windows)]
fn icacls(p: &Path, args: &[String]) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("icacls")
        .arg(p)
        .args(args)
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }
}

/// Deny this Windows user all access (Explorer, cmd, any program) until unlocked.
#[cfg(windows)]
pub fn vault_lock(p: &Path) -> Result<(), String> {
    let user = std::env::var("USERNAME").map_err(|e| e.to_string())?;
    icacls(p, &["/deny".into(), format!("{user}:(OI)(CI)F")])
}
#[cfg(not(windows))]
pub fn vault_lock(_p: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(windows)]
pub fn vault_unlock(p: &Path) -> Result<(), String> {
    let user = std::env::var("USERNAME").map_err(|e| e.to_string())?;
    icacls(p, &["/remove:d".into(), user])
}
#[cfg(not(windows))]
pub fn vault_unlock(_p: &Path) -> Result<(), String> {
    Ok(())
}

// ---------------------------------------------------------------- native dialogs

#[cfg(windows)]
pub fn pick_folder() -> Option<PathBuf> {
    rfd::FileDialog::new().pick_folder()
}
#[cfg(not(windows))]
pub fn pick_folder() -> Option<PathBuf> {
    None
}

#[cfg(windows)]
pub fn pick_files() -> Vec<PathBuf> {
    rfd::FileDialog::new().pick_files().unwrap_or_default()
}
#[cfg(not(windows))]
pub fn pick_files() -> Vec<PathBuf> {
    Vec::new()
}

/// Apps (by detected name) suitable for a file extension.
pub fn apps_for_ext(ext: &str, apps: &[(String, PathBuf)]) -> Vec<(String, PathBuf)> {
    let names: &[&str] = match ext {
        "txt" | "md" | "log" | "json" | "xml" | "ini" | "cfg" | "yaml" | "yml" | "toml" | "bat" | "cmd" | "sql" | "java" | "py" | "js" | "ts" | "html" | "css" | "c" | "cpp" | "h" | "rs" => {
            &["Notepad", "Notepad++", "VS Code", "Word", "WordPad"]
        }
        "csv" => &["Excel", "Notepad", "VS Code"],
        "doc" | "docx" | "rtf" | "odt" => &["Word", "WordPad", "LibreOffice"],
        "xls" | "xlsx" | "ods" => &["Excel", "LibreOffice"],
        "ppt" | "pptx" | "odp" => &["PowerPoint", "LibreOffice"],
        "pdf" => &["Microsoft Edge", "Google Chrome", "Adobe Acrobat", "Firefox", "Word"],
        _ => &[],
    };
    names.iter().filter_map(|n| apps.iter().find(|a| a.0 == *n).cloned()).collect()
}

pub fn wants_choice(ext: &str) -> bool {
    !apps_for_ext(ext, &[("x".to_string(), PathBuf::new())]).is_empty() || matches!(ext, "txt" | "md" | "log" | "json" | "xml" | "csv" | "doc" | "docx" | "rtf" | "odt" | "xls" | "xlsx" | "ppt" | "pptx" | "pdf" | "ini" | "cfg" | "yaml" | "yml" | "toml" | "bat" | "cmd" | "sql" | "html" | "css")
}
