//! Self-updater: checks the latest GitHub Release and swaps the running .exe.
use std::fs;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// CHANGE THIS to your GitHub "username/repository".
pub const REPO: &str = "ASHISHRANA982/NOVA";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const ASSET: &str = "ashish-explorer.exe";

#[derive(Clone)]
pub enum State {
    Idle,
    Checking,
    UpToDate,
    Available { version: String, url: String },
    Downloading,
    Error(String),
}

pub struct Updater {
    pub state: Arc<Mutex<State>>,
    last_check: Option<Instant>,
}

fn parse(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches('v').split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

fn fetch_latest() -> Result<State, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let resp = ureq::get(&url)
        .set("User-Agent", "ashish-explorer-updater")
        .set("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(15))
        .call()
        .map_err(|e| format!("Update check failed: {e}"))?;
    let json: serde_json::Value = resp.into_json().map_err(|e| e.to_string())?;
    let tag = json["tag_name"].as_str().unwrap_or("").to_string();
    if parse(&tag) <= parse(CURRENT) {
        return Ok(State::UpToDate);
    }
    let asset_url = json["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["name"].as_str() == Some(ASSET)))
        .and_then(|x| x["browser_download_url"].as_str())
        .ok_or("Latest release has no ashish-explorer.exe")?;
    Ok(State::Available { version: tag.trim_start_matches('v').to_string(), url: asset_url.to_string() })
}

fn download_and_swap(url: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("No exe folder")?.to_path_buf();
    let new = dir.join("ashish-explorer.update.exe");
    let old = dir.join("ashish-explorer.old.exe");
    let resp = ureq::get(url)
        .set("User-Agent", "ashish-explorer-updater")
        .timeout(Duration::from_secs(300))
        .call()
        .map_err(|e| format!("Download failed: {e}"))?;
    {
        let mut f = fs::File::create(&new).map_err(|e| e.to_string())?;
        io::copy(&mut resp.into_reader(), &mut f).map_err(|e| e.to_string())?;
    }
    if fs::metadata(&new).map(|m| m.len()).unwrap_or(0) < 100_000 {
        let _ = fs::remove_file(&new);
        return Err("Downloaded file looks invalid".into());
    }
    let _ = fs::remove_file(&old);
    // Windows allows renaming a running exe, so swap it out and start the new one.
    fs::rename(&exe, &old).map_err(|e| format!("Cannot replace app (folder not writable?): {e}"))?;
    if let Err(e) = fs::rename(&new, &exe) {
        let _ = fs::rename(&old, &exe);
        return Err(e.to_string());
    }
    std::process::Command::new(&exe).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

/// Remove the leftover file from the previous update.
pub fn cleanup_old() {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let _ = fs::remove_file(dir.join("ashish-explorer.old.exe"));
            let _ = fs::remove_file(dir.join("ashish-explorer.update.exe"));
        }
    }
}

impl Updater {
    pub fn new() -> Self {
        cleanup_old();
        Updater { state: Arc::new(Mutex::new(State::Idle)), last_check: None }
    }

    /// Checks at startup and then every 30 minutes.
    pub fn tick(&mut self, ctx: &egui::Context) {
        let due = match self.last_check {
            None => true,
            Some(t) => t.elapsed() > Duration::from_secs(1800),
        };
        if due && !REPO.starts_with("YOUR_") {
            self.check(ctx);
        }
    }

    pub fn check(&mut self, ctx: &egui::Context) {
        self.last_check = Some(Instant::now());
        *self.state.lock().unwrap() = State::Checking;
        let (st, ctx2) = (self.state.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = fetch_latest().unwrap_or_else(State::Error);
            *st.lock().unwrap() = r;
            ctx2.request_repaint();
        });
    }

    pub fn install(&self, url: String, ctx: &egui::Context) {
        *self.state.lock().unwrap() = State::Downloading;
        let (st, ctx2) = (self.state.clone(), ctx.clone());
        std::thread::spawn(move || match download_and_swap(&url) {
            Ok(()) => std::process::exit(0),
            Err(e) => {
                *st.lock().unwrap() = State::Error(e);
                ctx2.request_repaint();
            }
        });
    }
}
