use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ToolbarConfig {
    pub show_search: bool,
    pub show_view_switcher: bool,
    pub show_favorites_filter: bool,
    pub show_duplicates: bool,
    pub show_refresh: bool,
    pub show_upload_status: bool,
}

impl Default for ToolbarConfig {
    fn default() -> Self {
        Self {
            show_search: true,
            show_view_switcher: true,
            show_favorites_filter: true,
            show_duplicates: true,
            show_refresh: true,
            show_upload_status: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GalleryConfig {
    pub root_folders: Vec<String>,
    pub phone_recents_folders: Vec<String>,
    pub upload_watch_folders: Vec<String>,
    pub theme_mode: String, // "light" | "graphite" | "midnight" | "pure-black"
    pub accent_id: String,  // "indigo" | "teal" | "coral" | "sage" | "amber" | "violet"
    pub thumbnail_size: String, // "normal" | "large"
    pub grid_cell_px: u32,
    pub toolbar: ToolbarConfig,
    pub google_client_id: String,
    pub google_client_secret: String,
    pub google_upload_paused: bool,
    pub sync_theme_with_pc: bool,
}

impl Default for GalleryConfig {
    fn default() -> Self {
        let pictures = dirs::picture_dir().unwrap_or_else(|| PathBuf::from("."));
        let downloads = dirs::download_dir().unwrap_or_else(|| PathBuf::from("."));
        let eco_downloads = downloads.join("Ecosystem");
        let eco_pictures = pictures.join("Ecosystem");

        let mut root_folders = Vec::new();
        root_folders.push(pictures.to_string_lossy().to_string());
        if eco_downloads.exists() || eco_downloads != pictures {
            root_folders.push(eco_downloads.to_string_lossy().to_string());
        }

        let phone_recents_folders = vec![
            eco_downloads.to_string_lossy().to_string(),
            eco_pictures.to_string_lossy().to_string(),
        ];

        Self {
            root_folders,
            phone_recents_folders,
            upload_watch_folders: vec![eco_pictures.to_string_lossy().to_string()],
            theme_mode: "light".to_string(),
            accent_id: "blue".to_string(),
            thumbnail_size: "large".to_string(),
            grid_cell_px: 196,
            toolbar: ToolbarConfig::default(),
            google_client_id: String::new(),
            google_client_secret: String::new(),
            google_upload_paused: true,
            sync_theme_with_pc: true,
        }
    }
}

pub fn config_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("ecosystem-gallery")
}

pub fn data_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("ecosystem-gallery")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

pub fn db_path() -> PathBuf {
    data_dir().join("gallery.db")
}

pub fn gallery_socket_path() -> PathBuf {
    if let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") {
        let trimmed = runtime.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("ecosystem-gallery.sock");
        }
    }
    config_dir().join("gallery.sock")
}

pub fn pc_ipc_socket_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("ecosystem-pc")
        .join("ipc.sock")
}

pub fn load_config_from(path: &Path) -> GalleryConfig {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<GalleryConfig>(&s).ok())
        .unwrap_or_default()
}

pub fn save_config_to(path: &Path, cfg: &GalleryConfig) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Create config dir failed: {}", e))?;
    }
    let json = serde_json::to_string_pretty(cfg)
        .map_err(|e| format!("Serialize config failed: {}", e))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json).map_err(|e| format!("Write config tmp failed: {}", e))?;
    fs::rename(&tmp, path).map_err(|e| format!("Commit config failed: {}", e))?;
    Ok(())
}

pub fn load_config() -> GalleryConfig {
    load_config_from(&config_path())
}

pub fn save_config(cfg: &GalleryConfig) -> Result<(), String> {
    save_config_to(&config_path(), cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrips_and_uses_defaults_when_missing() {
        let tmp = std::env::temp_dir().join(format!("eco-gal-cfg-{}.json", std::process::id()));
        let _ = fs::remove_file(&tmp);
        let def = load_config_from(&tmp);
        assert_eq!(def.theme_mode, "light");
        assert_eq!(def.accent_id, "blue");
        assert!(def.toolbar.show_duplicates);

        let mut custom = def.clone();
        custom.accent_id = "teal".to_string();
        custom.grid_cell_px = 240;
        save_config_to(&tmp, &custom).unwrap();
        let loaded = load_config_from(&tmp);
        assert_eq!(loaded.accent_id, "teal");
        assert_eq!(loaded.grid_cell_px, 240);
        let _ = fs::remove_file(&tmp);
    }
}
