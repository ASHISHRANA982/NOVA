use rayon::prelude::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use walkdir::WalkDir;

#[derive(Clone, Debug, PartialEq)]
pub enum CategoryFilter {
    All,
    Apps,
    Media,
    Docs,
    Archives,
}

#[derive(Clone, Debug)]
pub struct SearchQuery {
    pub root: PathBuf,
    pub text: String,
    pub extension: String,
    pub min_mb: Option<f64>,
    pub max_mb: Option<f64>,
    pub category: CategoryFilter,
    pub max_results: usize,
}

#[derive(Clone, Debug)]
pub struct SearchHit {
    pub path: PathBuf,
    pub size: u64,
    pub ext: String,
}

pub fn run_search(q: &SearchQuery, scanned_count: Arc<AtomicUsize>) -> Vec<SearchHit> {
    let needle = q.text.trim().to_lowercase();
    let ext_filter = q.extension.trim().trim_start_matches('.').to_lowercase();

    let entries: Vec<_> = WalkDir::new(&q.root)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .collect();

    scanned_count.fetch_add(entries.len(), Ordering::Relaxed);

    let mut hits: Vec<SearchHit> = entries
        .par_iter()
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name()?.to_string_lossy().to_lowercase();
            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default();

            if !needle.is_empty() && !name.contains(&needle) {
                return None;
            }
            if !ext_filter.is_empty() && ext != ext_filter {
                return None;
            }
            if !matches_category(&ext, &q.category) {
                return None;
            }

            let size = entry.metadata().ok()?.len();
            let size_mb = size as f64 / (1024.0 * 1024.0);
            if let Some(min) = q.min_mb {
                if size_mb < min {
                    return None;
                }
            }
            if let Some(max) = q.max_mb {
                if size_mb > max {
                    return None;
                }
            }

            Some(SearchHit {
                path: path.to_path_buf(),
                size,
                ext,
            })
        })
        .collect();

    hits.sort_by(|a, b| b.size.cmp(&a.size));
    hits.truncate(q.max_results);
    hits
}

fn matches_category(ext: &str, cat: &CategoryFilter) -> bool {
    match cat {
        CategoryFilter::All => true,
        CategoryFilter::Apps => matches!(ext, "exe" | "msi" | "lnk" | "bat" | "ps1"),
        CategoryFilter::Media => matches!(ext, "mp4" | "mkv" | "avi" | "mp3" | "wav" | "png" | "jpg" | "jpeg" | "webp"),
        CategoryFilter::Docs => matches!(ext, "pdf" | "doc" | "docx" | "xls" | "xlsx" | "txt" | "md" | "csv"),
        CategoryFilter::Archives => matches!(ext, "zip" | "rar" | "7z" | "tar" | "gz"),
    }
}
