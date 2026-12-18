use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Clone, Debug)]
pub struct CleanCandidate {
    pub label: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub selected: bool,
}

pub fn scan_temp_candidates() -> Vec<CleanCandidate> {
    let mut roots = Vec::new();
    if let Ok(temp) = std::env::var("TEMP") {
        roots.push(("User Temp Files", PathBuf::from(temp)));
    }
    if let Some(local) = dirs::cache_dir() {
        roots.push(("App Cache", local));
    }

    let mut out = Vec::new();
    for (label, p) in roots {
        if !p.exists() {
            continue;
        }
        let mut bytes = 0u64;
        for entry in WalkDir::new(&p).max_depth(3).into_iter().flatten() {
            if entry.file_type().is_file() {
                bytes += entry.metadata().map(|m| m.len()).unwrap_or(0);
            }
        }
        out.push(CleanCandidate {
            label: label.to_string(),
            path: p,
            bytes,
            selected: false,
        });
    }
    out
}

pub fn find_duplicates(root: &Path, max_files: usize) -> Vec<Vec<PathBuf>> {
    let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    for entry in WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .flatten()
        .take(max_files)
    {
        if entry.file_type().is_file() {
            if let Ok(meta) = entry.metadata() {
                if meta.len() >= 1024 {
                    by_size.entry(meta.len()).or_default().push(entry.path().to_path_buf());
                }
            }
        }
    }

    let mut by_hash: HashMap<String, Vec<PathBuf>> = HashMap::new();
    for (_size, paths) in by_size.into_iter().filter(|(_, v)| v.len() > 1) {
        for p in paths {
            if let Some(h) = sha256_file(&p) {
                by_hash.entry(h).or_default().push(p);
            }
        }
    }

    by_hash.into_values().filter(|v| v.len() > 1).collect()
}

fn sha256_file(path: &Path) -> Option<String> {
    let mut f = File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(format!("{:x}", hasher.finalize()))
}
