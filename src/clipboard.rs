//! System clipboard integration: paste files / images copied in other apps.
use std::path::{Path, PathBuf};

/// Written to the clipboard when copying inside the app, so a later paste
/// knows the internal clipboard is the newest.
pub const MARKER: &str = "ashish-explorer-internal-clipboard";

pub enum SysClip {
    Internal,
    Files(Vec<PathBuf>),
    Image { w: usize, h: usize, rgba: Vec<u8> },
    Empty,
}

pub fn read() -> SysClip {
    let Ok(mut c) = arboard::Clipboard::new() else { return SysClip::Empty };
    if let Ok(t) = c.get_text() {
        if t == MARKER {
            return SysClip::Internal;
        }
    }
    if let Ok(files) = c.get().file_list() {
        if !files.is_empty() {
            return SysClip::Files(files);
        }
    }
    if let Ok(img) = c.get_image() {
        return SysClip::Image { w: img.width, h: img.height, rgba: img.bytes.into_owned() };
    }
    SysClip::Empty
}

pub fn save_image(dir: &Path, w: usize, h: usize, rgba: Vec<u8>) -> Result<PathBuf, String> {
    let img = image::RgbaImage::from_raw(w as u32, h as u32, rgba).ok_or("Bad image data")?;
    let mut p = dir.join("Pasted image.png");
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("Pasted image ({n}).png"));
        n += 1;
    }
    img.save(&p).map_err(|e| e.to_string())?;
    Ok(p)
}

/// Ctrl+V detection that works even when the clipboard has no text
/// (egui only reports a paste event for text).
#[cfg(windows)]
pub fn ctrl_v_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    unsafe { (GetAsyncKeyState(0x11) as u16 & 0x8000) != 0 && (GetAsyncKeyState(0x56) as u16 & 0x8000) != 0 }
}
#[cfg(not(windows))]
pub fn ctrl_v_down() -> bool {
    false
}
