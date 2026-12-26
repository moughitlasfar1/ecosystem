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
    pub theme_mode: String, // "light" | 12 dark styles ("dark" | "midnight" | ...)
    pub match_system_theme: bool,
    pub accent_id: String,  // "auto" | 17 curated vibrant accents (legacy ids mapped)
    pub default_view: String, // "grid" | "list" | "folders"
    pub sort_order: String, // "newest" | "oldest" | "name_asc" | "name_desc" | "size_desc"
    pub recursive_scan: bool,
    pub show_hidden_files: bool,
    pub thumbnail_size: String, // "normal" | "large"
    pub grid_cell_px: u32,
    pub video_autoplay: bool,
    pub video_mute_default: bool,
    pub video_loop: bool,
    pub generate_video_thumbnails: bool,
    pub auto_open_heavy_videos_in_mpv: bool,
    pub preferred_video_player: String, // "mpv" | "vlc" | "system"
    pub clipboard_copy_mode: String,    // "smart" | "image" | "uri"
    pub thumb_cache_limit_mb: u64,
    pub max_workers: usize,
    pub show_memory_strip: bool,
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
            match_system_theme: false,
            accent_id: "cobalt".to_string(),
            default_view: "grid".to_string(),
            sort_order: "newest".to_string(),
            recursive_scan: true,
            show_hidden_files: false,
            thumbnail_size: "large".to_string(),
            grid_cell_px: 196,
            video_autoplay: true,
            video_mute_default: false,
            video_loop: false,
            generate_video_thumbnails: true,
            auto_open_heavy_videos_in_mpv: true,
            preferred_video_player: "mpv".to_string(),
            clipboard_copy_mode: "smart".to_string(),
            thumb_cache_limit_mb: 512,
            max_workers: 4,
            show_memory_strip: true,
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
        assert!(!def.match_system_theme);
        assert_eq!(def.accent_id, "cobalt");
        assert!(def.toolbar.show_duplicates);

        let mut custom = def.clone();
        custom.accent_id = "teal".to_string();
        custom.grid_cell_px = 240;
        custom.default_view = "list".to_string();
        custom.preferred_video_player = "vlc".to_string();
        custom.clipboard_copy_mode = "uri".to_string();
        custom.max_workers = 6;
        save_config_to(&tmp, &custom).unwrap();
        let loaded = load_config_from(&tmp);
        assert_eq!(loaded.accent_id, "teal");
        assert_eq!(loaded.grid_cell_px, 240);
        assert_eq!(loaded.default_view, "list");
        assert_eq!(loaded.preferred_video_player, "vlc");
        assert_eq!(loaded.clipboard_copy_mode, "uri");
        assert_eq!(loaded.max_workers, 6);

        // Verify backward compatibility with legacy config JSON missing new fields
        let legacy = r#"{"theme_mode":"dark","accent_id":"indigo","grid_cell_px":180}"#;
        fs::write(&tmp, legacy).unwrap();
        let migrated = load_config_from(&tmp);
        assert_eq!(migrated.theme_mode, "dark");
        assert_eq!(migrated.accent_id, "indigo");
        assert_eq!(migrated.grid_cell_px, 180);
        assert_eq!(migrated.default_view, "grid");
        assert_eq!(migrated.sort_order, "newest");
        assert!(migrated.recursive_scan);
        assert!(!migrated.show_hidden_files);
        assert!(migrated.video_autoplay);
        assert!(migrated.generate_video_thumbnails);
        assert!(migrated.auto_open_heavy_videos_in_mpv);
        assert_eq!(migrated.preferred_video_player, "mpv");
        assert_eq!(migrated.clipboard_copy_mode, "smart");
        assert_eq!(migrated.thumb_cache_limit_mb, 512);
        assert_eq!(migrated.max_workers, 4);

        let _ = fs::remove_file(&tmp);
    }
}
