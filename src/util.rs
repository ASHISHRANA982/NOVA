use std::cmp::Ordering;
use std::time::SystemTime;

pub fn human_size(b: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if b < 1024 {
        return format!("{} B", b);
    }
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < 4 {
        v /= 1024.0;
        i += 1;
    }
    format!("{:.1} {}", v, U[i])
}

pub fn fmt_time(t: Option<SystemTime>) -> String {
    match t {
        Some(t) => {
            let dt: chrono::DateTime<chrono::Local> = t.into();
            dt.format("%d-%m-%Y %H:%M").to_string()
        }
        None => String::new(),
    }
}

pub fn fmt_secs(s: i64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_opt(s, 0)
        .single()
        .map(|d| d.format("%d-%m-%Y").to_string())
        .unwrap_or_default()
}

pub fn secs(t: SystemTime) -> i64 {
    match t.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(_) => 0,
    }
}

/// Extension slice (no dot, original case) of a file name.
pub fn ext_slice(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() => &name[i + 1..],
        _ => "",
    }
}

pub fn ext_of(name: &str) -> String {
    ext_slice(name).to_lowercase()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Category {
    Apps,
    Media,
    Docs,
    Archives,
    Other,
}

impl Category {
    pub fn idx(self) -> usize {
        match self {
            Category::Apps => 0,
            Category::Media => 1,
            Category::Docs => 2,
            Category::Archives => 3,
            Category::Other => 4,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Category::Apps => "Apps",
            Category::Media => "Media",
            Category::Docs => "Docs",
            Category::Archives => "Archives",
            Category::Other => "Other",
        }
    }
    pub fn from_idx(i: usize) -> Category {
        match i {
            0 => Category::Apps,
            1 => Category::Media,
            2 => Category::Docs,
            3 => Category::Archives,
            _ => Category::Other,
        }
    }
}

/// Allocation-free category lookup (case-insensitive for ASCII extensions).
pub fn category_of_ext(ext: &str) -> Category {
    if ext.is_empty() || ext.len() > 8 {
        return Category::Other;
    }
    let mut b = [0u8; 8];
    for (i, c) in ext.bytes().enumerate() {
        b[i] = c.to_ascii_lowercase();
    }
    match std::str::from_utf8(&b[..ext.len()]).unwrap_or("") {
        "exe" | "msi" | "bat" | "cmd" | "lnk" | "appx" | "msix" | "apk" | "com" | "scr" => Category::Apps,
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "svg" | "ico" | "heic" | "tiff" | "mp4"
        | "mkv" | "avi" | "mov" | "wmv" | "webm" | "flv" | "mp3" | "wav" | "flac" | "m4a" | "ogg"
        | "aac" | "wma" => Category::Media,
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "rtf" | "csv"
        | "odt" | "ods" | "json" | "xml" | "html" | "htm" => Category::Docs,
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "iso" | "cab" => Category::Archives,
        _ => Category::Other,
    }
}

pub fn category_of_name(name: &str) -> Category {
    category_of_ext(ext_slice(name))
}

pub fn file_icon(is_dir: bool, ext: &str) -> &'static str {
    if is_dir {
        return "📁";
    }
    let mut b = [0u8; 8];
    if ext.len() > 8 {
        return "📄";
    }
    for (i, c) in ext.bytes().enumerate() {
        b[i] = c.to_ascii_lowercase();
    }
    match std::str::from_utf8(&b[..ext.len()]).unwrap_or("") {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "svg" | "ico" | "heic" | "tiff" => "🖼",
        "mp3" | "wav" | "flac" | "m4a" | "ogg" | "aac" | "wma" => "🎵",
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "flv" => "🎬",
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "iso" | "cab" => "📦",
        "exe" | "msi" | "bat" | "cmd" | "lnk" | "appx" => "⚙",
        _ => "📄",
    }
}

pub fn type_label(is_dir: bool, ext: &str) -> String {
    if is_dir {
        "File folder".to_string()
    } else if ext.is_empty() {
        "File".to_string()
    } else {
        format!("{} File", ext.to_uppercase())
    }
}

pub fn truncate_middle(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max || max < 8 {
        return s.to_string();
    }
    let keep = max - 3;
    let head = keep / 2;
    let tail = keep - head;
    let h: String = chars[..head].iter().collect();
    let t: String = chars[chars.len() - tail..].iter().collect();
    format!("{}...{}", h, t)
}

/// Natural, case-insensitive compare ("file2" < "file10").
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let a = a.to_lowercase();
    let b = b.to_lowercase();
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                if x.is_ascii_digit() && y.is_ascii_digit() {
                    let mut na = String::new();
                    while let Some(&c) = ai.peek() {
                        if c.is_ascii_digit() {
                            na.push(c);
                            ai.next();
                        } else {
                            break;
                        }
                    }
                    let mut nb = String::new();
                    while let Some(&c) = bi.peek() {
                        if c.is_ascii_digit() {
                            nb.push(c);
                            bi.next();
                        } else {
                            break;
                        }
                    }
                    let na = na.trim_start_matches('0');
                    let nb = nb.trim_start_matches('0');
                    let o = na.len().cmp(&nb.len()).then_with(|| na.cmp(nb));
                    if o != Ordering::Equal {
                        return o;
                    }
                } else {
                    if x != y {
                        return x.cmp(&y);
                    }
                    ai.next();
                    bi.next();
                }
            }
        }
    }
}

/// Library kinds: 0 image, 1 video, 2 document, 3 audio, 255 none.
pub fn kind_of_ext(ext: &str) -> u8 {
    if ext.is_empty() || ext.len() > 8 {
        return 255;
    }
    let mut b = [0u8; 8];
    for (i, c) in ext.bytes().enumerate() {
        b[i] = c.to_ascii_lowercase();
    }
    match std::str::from_utf8(&b[..ext.len()]).unwrap_or("") {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "svg" | "heic" | "tiff" | "raw" => 0,
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "flv" | "3gp" | "m4v" => 1,
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "rtf" | "csv" | "odt"
        | "ods" | "odp" | "md" => 2,
        "mp3" | "wav" | "flac" | "m4a" | "ogg" | "aac" | "wma" => 3,
        _ => 255,
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}
