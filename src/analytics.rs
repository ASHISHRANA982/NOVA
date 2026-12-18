use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct FolderUsage {
    pub path: PathBuf,
    pub bytes: u64,
}

pub fn scan_folder_sizes(root: &Path) -> (u64, Vec<FolderUsage>) {
    let mut totals: HashMap<PathBuf, u64> = HashMap::new();
    let mut grand_total = 0u64;

    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let p = entry.path();
            let sz = dir_or_file_size(&p);
            grand_total += sz;
            totals.insert(p, sz);
        }
    }

    let mut ranked: Vec<FolderUsage> = totals
        .into_iter()
        .map(|(path, bytes)| FolderUsage { path, bytes })
        .collect();
    ranked.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    ranked.truncate(20);
    (grand_total, ranked)
}

fn dir_or_file_size(path: &Path) -> u64 {
    if path.is_file() {
        return fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    }
    let mut sum = 0u64;
    if let Ok(rd) = fs::read_dir(path) {
        for e in rd.flatten() {
            sum += dir_or_file_size(&e.path());
        }
    }
    sum
}
