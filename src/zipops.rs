//! ZIP compress / extract and Office-document text preview.
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

use crate::fsops::{self, Job};

fn collect(src: &Path, base: &Path, out: &mut Vec<(PathBuf, String, bool)>) {
    let rel = src.strip_prefix(base).unwrap_or(src).to_string_lossy().replace('\\', "/");
    if src.is_dir() {
        out.push((src.to_path_buf(), format!("{rel}/"), true));
        if let Ok(rd) = fs::read_dir(src) {
            for e in rd.flatten() {
                collect(&e.path(), base, out);
            }
        }
    } else {
        out.push((src.to_path_buf(), rel, false));
    }
}

pub fn spawn_zip(sources: Vec<PathBuf>, dest: PathBuf) -> Job {
    let job = Job::new(format!("Compressing to {}", dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
    let h = job.handles();
    std::thread::spawn(move || {
        let r = (|| -> Result<(), String> {
            let mut files = Vec::new();
            for s in &sources {
                let base = s.parent().unwrap_or(Path::new(""));
                collect(s, base, &mut files);
            }
            let total: u64 = files.iter().filter(|f| !f.2).map(|f| fs::metadata(&f.0).map(|m| m.len()).unwrap_or(0)).sum();
            h.total.store(total.max(1), Relaxed);
            let out = fs::File::create(&dest).map_err(|e| e.to_string())?;
            let mut zw = zip::ZipWriter::new(out);
            let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            let mut buf = vec![0u8; 1 << 18];
            for (path, name, is_dir) in files {
                if h.cancel.load(Relaxed) {
                    return Err("Cancelled".into());
                }
                if is_dir {
                    zw.add_directory(name, opts).map_err(|e| e.to_string())?;
                    continue;
                }
                let Ok(mut f) = fs::File::open(&path) else { continue };
                zw.start_file(name, opts).map_err(|e| e.to_string())?;
                loop {
                    let n = f.read(&mut buf).map_err(|e| e.to_string())?;
                    if n == 0 {
                        break;
                    }
                    zw.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                    h.done.fetch_add(n as u64, Relaxed);
                }
            }
            zw.finish().map_err(|e| e.to_string())?;
            Ok(())
        })();
        if let Err(e) = r {
            let _ = fs::remove_file(&dest);
            *h.error.lock().unwrap() = Some(e);
        }
        h.finished.store(true, Relaxed);
    });
    job
}

pub fn spawn_unzip(zip_path: PathBuf, dest: PathBuf) -> Job {
    let job = Job::new(format!("Extracting {}", zip_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
    let h = job.handles();
    std::thread::spawn(move || {
        let r = (|| -> Result<(), String> {
            let f = fs::File::open(&zip_path).map_err(|e| e.to_string())?;
            let mut ar = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
            h.total.store((ar.len() as u64).max(1), Relaxed);
            fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
            for i in 0..ar.len() {
                if h.cancel.load(Relaxed) {
                    return Err("Cancelled".into());
                }
                let mut e = ar.by_index(i).map_err(|e| e.to_string())?;
                let Some(rel) = e.enclosed_name() else { continue };
                let out = dest.join(rel);
                if e.is_dir() {
                    fs::create_dir_all(&out).map_err(|e| e.to_string())?;
                } else {
                    if let Some(p) = out.parent() {
                        fs::create_dir_all(p).map_err(|e| e.to_string())?;
                    }
                    let mut of = fs::File::create(&out).map_err(|e| e.to_string())?;
                    io::copy(&mut e, &mut of).map_err(|e| e.to_string())?;
                }
                h.done.fetch_add(1, Relaxed);
            }
            Ok(())
        })();
        if let Err(e) = r {
            *h.error.lock().unwrap() = Some(e);
        }
        h.finished.store(true, Relaxed);
    });
    job
}

fn strip_tags(xml: &str, para_end: &str) -> String {
    let xml = xml.replace(para_end, "\n");
    let mut out = String::new();
    let mut in_tag = false;
    for c in xml.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'")
}

/// Plain-text preview of .docx / .pptx / .xlsx (first ~6000 chars).
pub fn office_text(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    let f = fs::File::open(path).ok()?;
    let mut ar = zip::ZipArchive::new(f).ok()?;
    let mut text = String::new();
    match ext.as_str() {
        "docx" => {
            let mut s = String::new();
            ar.by_name("word/document.xml").ok()?.read_to_string(&mut s).ok()?;
            text = strip_tags(&s, "</w:p>");
        }
        "xlsx" => {
            let mut s = String::new();
            ar.by_name("xl/sharedStrings.xml").ok()?.read_to_string(&mut s).ok()?;
            text = strip_tags(&s, "</si>");
        }
        "pptx" => {
            let mut names: Vec<String> = (0..ar.len())
                .filter_map(|i| ar.by_index(i).ok().map(|f| f.name().to_string()))
                .filter(|n| n.starts_with("ppt/slides/slide") && n.ends_with(".xml"))
                .collect();
            names.sort();
            for (i, n) in names.iter().enumerate().take(12) {
                let mut s = String::new();
                if let Ok(mut f) = ar.by_name(n) {
                    let _ = f.read_to_string(&mut s);
                }
                text.push_str(&format!("--- Slide {} ---\n{}\n", i + 1, strip_tags(&s, "</a:p>")));
            }
        }
        _ => return None,
    }
    let t: String = text.chars().take(6000).collect();
    Some(t)
}

pub fn unique_zip(dir: &Path, stem: &str) -> PathBuf {
    let mut p = dir.join(format!("{stem}.zip"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{stem} ({n}).zip"));
        n += 1;
    }
    p
}

pub fn unique_dir(dir: &Path, stem: &str) -> PathBuf {
    let mut p = dir.join(stem);
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{stem} ({n})"));
        n += 1;
    }
    p
}

pub fn _use_fsops() {
    let _ = fsops::open_path;
}
