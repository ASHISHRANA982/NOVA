use chrono::{DateTime, Local};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct FsEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub modified: String,
    pub ext: String,
}

#[derive(Clone, Debug)]
pub struct DriveInfo {
    pub mount: String,
    pub total_bytes: u64,
    pub used_bytes: u64,
}

pub fn list_drives() -> Vec<DriveInfo> {
    let mut disks = sysinfo::Disks::new_with_refreshed_list();
    disks.refresh(true);
    disks
        .iter()
        .map(|d| {
            let total = d.total_space();
            let avail = d.available_space();
            DriveInfo {
                mount: d.mount_point().to_string_lossy().to_string(),
                total_bytes: total,
                used_bytes: total.saturating_sub(avail),
            }
        })
        .collect()
}

pub fn read_dir_entries(dir: &Path, show_hidden: bool) -> Result<Vec<FsEntry>, String> {
    let rd = fs::read_dir(dir).map_err(|e| e.to_string())?;
    let mut out = Vec::new();

    for item in rd.flatten() {
        let path = item.path();
        let name = item.file_name().to_string_lossy().to_string();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        let meta = fs::metadata(&path).ok();
        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
        let size = if is_dir {
            0
        } else {
            meta.as_ref().map(|m| m.len()).unwrap_or(0)
        };
        let modified = meta
            .and_then(|m| m.modified().ok())
            .map(|t| {
                let dt: DateTime<Local> = t.into();
                dt.format("%Y-%m-%d %H:%M").to_string()
            })
            .unwrap_or_default();
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();

        out.push(FsEntry {
            name,
            path,
            is_dir,
            size,
            modified,
            ext,
        });
    }

    out.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(out)
}

pub fn create_folder(parent: &Path, name: &str) -> Result<(), String> {
    fs::create_dir_all(parent.join(name)).map_err(|e| e.to_string())
}

pub fn rename_entry(path: &Path, new_name: &str) -> Result<PathBuf, String> {
    let parent = path.parent().ok_or("No parent directory")?;
    let target = parent.join(new_name);
    fs::rename(path, &target).map_err(|e| e.to_string())?;
    Ok(target)
}

pub fn copy_entry(src: &Path, dest_dir: &Path) -> Result<(), String> {
    let name = src.file_name().ok_or("Invalid file name")?;
    let target = dest_dir.join(name);
    if src.is_dir() {
        copy_dir_recursive(src, &target)
    } else {
        fs::copy(src, &target).map(|_| ()).map_err(|e| e.to_string())
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for entry in fs::read_dir(src).map_err(|e| e.to_string())?.flatten() {
        let p = entry.path();
        let t = dst.join(entry.file_name());
        if p.is_dir() {
            copy_dir_recursive(&p, &t)?;
        } else {
            fs::copy(&p, &t).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

pub fn move_to_recycle_bin(path: &Path) -> Result<(), String> {
    trash::delete(path).map_err(|e| e.to_string())
}

pub fn reveal_in_explorer(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer")
            .arg("/select,")
            .arg(path)
            .spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let target = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
        let _ = open::that(target);
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}
