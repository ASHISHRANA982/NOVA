use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    pub dark: bool,
    pub show_hidden: bool,
    pub show_preview: bool,
    pub favorites: Vec<PathBuf>,
    pub total_cleaned: u64,
    pub default_drive: Option<PathBuf>,
    pub zoom: f32,
    pub icon_size: u8, // 0 small, 1 medium, 2 large
    pub grid_view: bool,
    pub protect_system: bool,
    pub protected: Vec<PathBuf>,
    pub vaults: Vec<PathBuf>,
    pub vault_salt: String,
    pub vault_hash: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            dark: true,
            show_hidden: false,
            show_preview: true,
            favorites: Vec::new(),
            total_cleaned: 0,
            default_drive: None,
            zoom: 1.1,
            icon_size: 1,
            grid_view: false,
            protect_system: true,
            protected: Vec::new(),
            vaults: Vec::new(),
            vault_salt: String::new(),
            vault_hash: String::new(),
        }
    }
}

fn path() -> PathBuf {
    dirs::config_dir().unwrap_or_default().join("AshishExplorer").join("config.json")
}

pub fn load() -> Config {
    std::fs::read_to_string(path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(cfg: &Config) {
    let p = path();
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(s) = serde_json::to_string_pretty(cfg) {
        let _ = std::fs::write(p, s);
    }
}
