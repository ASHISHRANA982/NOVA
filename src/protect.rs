//! Sensitive-item detection: decides when a permission prompt is needed.
use std::path::{Path, PathBuf};

use crate::config::Config;
use crate::util;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Level {
    High,
    Medium,
}

#[derive(Clone)]
pub struct Risk {
    pub level: Level,
    pub reason: String,
    pub impact: String,
}

pub struct Assessed {
    pub path: PathBuf,
    pub risk: Risk,
    pub details: Vec<(String, String)>,
}

fn lower(p: &Path) -> String {
    p.display().to_string().replace('/', "\\").to_lowercase()
}

fn under(path: &str, base: &str) -> bool {
    let b = base.trim_end_matches('\\');
    path == b || path.starts_with(&format!("{b}\\"))
}

pub fn assess(path: &Path, cfg: &Config) -> Option<Risk> {
    let p = lower(path);
    for v in &cfg.vaults {
        if under(&p, &lower(v)) {
            return Some(Risk {
                level: Level::Medium,
                reason: "This is inside one of your private vault folders.".into(),
                impact: "Changing it may remove data you wanted to keep private.".into(),
            });
        }
    }
    for s in &cfg.protected {
        if under(&p, &lower(s)) {
            return Some(Risk {
                level: Level::Medium,
                reason: "You marked this item as sensitive.".into(),
                impact: "Deleting, moving or renaming it may break your own important data.".into(),
            });
        }
    }
    if !cfg.protect_system {
        return None;
    }
    let win = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()).to_lowercase();
    let sys_dirs = [
        (win.clone(), "Windows operating system folder"),
        ("c:\\program files".to_string(), "Installed programs folder"),
        ("c:\\program files (x86)".to_string(), "Installed 32-bit programs folder"),
        ("c:\\programdata".to_string(), "Shared application data used by installed programs"),
        ("c:\\$recycle.bin".to_string(), "Recycle Bin storage"),
        ("c:\\system volume information".to_string(), "System restore data"),
        ("c:\\recovery".to_string(), "Windows recovery data"),
        ("c:\\boot".to_string(), "Windows boot files"),
    ];
    for (d, what) in sys_dirs {
        if under(&p, &d) {
            return Some(Risk {
                level: Level::High,
                reason: format!("{what}."),
                impact: "Deleting or changing this can stop Windows or your programs from working or starting.".into(),
            });
        }
    }
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if matches!(name.as_str(), "pagefile.sys" | "hiberfil.sys" | "swapfile.sys" | "bootmgr" | "ntuser.dat") {
        return Some(Risk {
            level: Level::High,
            reason: "Core Windows system file.".into(),
            impact: "Windows relies on this file; removing it can cause failures.".into(),
        });
    }
    if path.parent().is_none() {
        return Some(Risk {
            level: Level::High,
            reason: "This is the root of a drive.".into(),
            impact: "Everything on the drive lives here.".into(),
        });
    }
    if let Some(profile) = dirs::home_dir() {
        let h = lower(&profile);
        if p == h || p == format!("{h}\\appdata") {
            return Some(Risk {
                level: Level::High,
                reason: "Your Windows user profile.".into(),
                impact: "Contains your settings, documents and app data.".into(),
            });
        }
        if under(&p, &format!("{h}\\appdata\\roaming")) && matches!(util::ext_of(&name).as_str(), "dat" | "db") {
            return Some(Risk {
                level: Level::Medium,
                reason: "Application settings data.".into(),
                impact: "The related program may lose its settings.".into(),
            });
        }
    }
    if system_attr(path) {
        return Some(Risk {
            level: Level::High,
            reason: "Marked as a protected operating-system file.".into(),
            impact: "Windows hides these because changing them can damage the system.".into(),
        });
    }
    None
}

#[cfg(windows)]
pub fn system_attr(p: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    std::fs::metadata(p).map(|m| m.file_attributes() & 0x4 != 0).unwrap_or(false)
}
#[cfg(not(windows))]
pub fn system_attr(_p: &Path) -> bool {
    false
}

#[cfg(windows)]
fn attr_text(p: &Path) -> String {
    use std::os::windows::fs::MetadataExt;
    let a = std::fs::metadata(p).map(|m| m.file_attributes()).unwrap_or(0);
    let mut v = Vec::new();
    if a & 0x1 != 0 {
        v.push("Read-only");
    }
    if a & 0x2 != 0 {
        v.push("Hidden");
    }
    if a & 0x4 != 0 {
        v.push("System");
    }
    if v.is_empty() {
        "Normal".into()
    } else {
        v.join(", ")
    }
}
#[cfg(not(windows))]
fn attr_text(_p: &Path) -> String {
    "Normal".into()
}

pub fn assess_all(paths: &[PathBuf], cfg: &Config) -> Vec<Assessed> {
    let mut out = Vec::new();
    for p in paths {
        if let Some(risk) = assess(p, cfg) {
            let meta = std::fs::metadata(p).ok();
            let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let details = vec![
                ("Name".to_string(), if name.is_empty() { p.display().to_string() } else { name.clone() }),
                ("Location".to_string(), p.parent().map(|x| x.display().to_string()).unwrap_or_default()),
                ("Type".to_string(), util::type_label(is_dir, &util::ext_of(&name))),
                ("Size".to_string(), if is_dir { "Folder".into() } else { util::human_size(meta.as_ref().map(|m| m.len()).unwrap_or(0)) }),
                ("Modified".to_string(), util::fmt_time(meta.as_ref().and_then(|m| m.modified().ok()))),
                ("Attributes".to_string(), attr_text(p)),
            ];
            out.push(Assessed { path: p.clone(), risk, details });
        }
    }
    out
}
