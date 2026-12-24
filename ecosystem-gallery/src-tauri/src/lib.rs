pub mod config;
pub mod db;
pub mod drives;
pub mod duplicates;
pub mod ecosystem_ipc;
pub mod google_photos;
pub mod scanner;
pub mod thumbnails;
pub mod trash_ops;
pub mod watcher;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{http::Response, Manager, State};
use url::Url;

use crate::config::{load_config, save_config, GalleryConfig};
use crate::db::GalleryDb;
use crate::duplicates::DuplicateGroup;
use crate::google_photos::{clear_refresh_token, GooglePhotosManager, UploadStatus};
use crate::scanner::ScanResult;
use crate::thumbnails::{
    freedesktop_thumb_base_dir, get_or_generate_thumbnail, mime_for_path, ThumbTier,
};
use crate::trash_ops::{move_to_trash, undo_last_trash, TrashHistory, TrashResult};

pub struct GalleryAppState {
    pub config: Mutex<GalleryConfig>,
    pub db: Arc<GalleryDb>,
    pub trash_history: TrashHistory,
    pub uploader: Arc<GooglePhotosManager>,
    pub thumb_cache_dir: PathBuf,
    pub last_scan: Mutex<Option<ScanResult>>,
    pub _watcher: Mutex<Option<watcher::FolderWatcherHandle>>,
}

#[tauri::command]
fn get_config(state: State<'_, GalleryAppState>) -> GalleryConfig {
    state.config.lock().map(|c| c.clone()).unwrap_or_default()
}

#[tauri::command]
fn save_gallery_config(
    state: State<'_, GalleryAppState>,
    cfg: GalleryConfig,
) -> Result<GalleryConfig, String> {
    save_config(&cfg)?;
    state
        .uploader
        .update_credentials(cfg.google_client_id.clone(), cfg.google_client_secret.clone());
    state.uploader.set_paused(cfg.google_upload_paused);
    if let Ok(mut g) = state.config.lock() {
        *g = cfg.clone();
    }
    Ok(cfg)
}

#[tauri::command]
async fn scan_library(state: State<'_, GalleryAppState>) -> Result<ScanResult, String> {
    let (roots, recents) = {
        let cfg = state.config.lock().map_err(|_| "Lock poisoned".to_string())?;
        (cfg.root_folders.clone(), cfg.phone_recents_folders.clone())
    };
    let favs = state.db.list_favorites();
    let res = tokio::task::spawn_blocking(move || scanner::scan_folders(&roots, &recents, &favs))
        .await
        .map_err(|e| format!("Scan task failed: {}", e))?;
    if let Ok(mut last) = state.last_scan.lock() {
        *last = Some(res.clone());
    }
    Ok(res)
}

#[tauri::command]
fn list_mounted_drives() -> Vec<drives::DriveInfo> {
    drives::list_mounted_drives()
}

#[tauri::command]
async fn scan_folder_on_demand(
    state: State<'_, GalleryAppState>,
    path: String,
) -> Result<ScanResult, String> {
    let target = if path == "/" {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("/"))
            .to_string_lossy()
            .to_string()
    } else {
        path
    };
    let recents = state
        .config
        .lock()
        .map(|c| c.phone_recents_folders.clone())
        .unwrap_or_default();
    let favs = state.db.list_favorites();
    tokio::task::spawn_blocking(move || scanner::scan_folders(&[target], &recents, &favs))
        .await
        .map_err(|e| format!("Drive scan failed: {}", e))
}

#[tauri::command]
fn toggle_favorite(state: State<'_, GalleryAppState>, path: String) -> Result<bool, String> {
    let next = state.db.toggle_favorite(&path)?;
    if let Ok(mut last) = state.last_scan.lock() {
        if let Some(ref mut scan) = *last {
            if let Some(item) = scan.items.iter_mut().find(|i| i.path == path) {
                item.is_favorite = next;
            }
        }
    }
    Ok(next)
}

#[tauri::command]
fn trash_files(state: State<'_, GalleryAppState>, paths: Vec<String>) -> TrashResult {
    move_to_trash(&paths, &state.trash_history)
}

#[tauri::command]
fn undo_trash(state: State<'_, GalleryAppState>) -> Result<Vec<String>, String> {
    undo_last_trash(&state.trash_history)
}

#[tauri::command]
async fn scan_duplicates(
    state: State<'_, GalleryAppState>,
    include_perceptual: bool,
) -> Result<Vec<DuplicateGroup>, String> {
    let items = {
        if let Ok(last) = state.last_scan.lock() {
            last.as_ref().map(|s| s.items.clone())
        } else {
            None
        }
    }
    .unwrap_or_default();
    let db = Arc::clone(&state.db);
    tokio::task::spawn_blocking(move || {
        duplicates::find_duplicates(&items, &db, include_perceptual)
    })
    .await
    .map_err(|e| format!("Duplicate scan failed: {}", e))
}

#[tauri::command]
async fn pick_folder(app: tauri::AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::{DialogExt, FilePath};

    let (tx, rx) = tokio::sync::oneshot::channel::<Option<FilePath>>();
    app.dialog()
        .file()
        .set_title("Choose Gallery Folder")
        .pick_folder(move |fp| {
            let _ = tx.send(fp);
        });
    match rx.await {
        Ok(Some(FilePath::Path(p))) => Ok(Some(p.to_string_lossy().to_string())),
        Ok(Some(FilePath::Url(u))) => Ok(u
            .to_file_path()
            .ok()
            .map(|p| p.to_string_lossy().to_string())),
        Ok(None) => Ok(None),
        Err(_) => Err("Folder dialog failed to return.".to_string()),
    }
}

#[tauri::command]
fn cast_to_tv(path: String) -> Result<String, String> {
    ecosystem_ipc::cast_image_via_pc_hub(&path)
}

#[tauri::command]
fn copy_image_to_ecosystem(path: String) -> Result<String, String> {
    ecosystem_ipc::copy_image_via_pc_hub(&path)
}

#[tauri::command]
fn fetch_pc_theme() -> Option<ecosystem_ipc::PcThemeState> {
    ecosystem_ipc::fetch_theme_from_pc_hub()
}

#[tauri::command]
fn get_upload_status(state: State<'_, GalleryAppState>) -> UploadStatus {
    state.uploader.status()
}

#[tauri::command]
fn set_upload_paused(state: State<'_, GalleryAppState>, paused: bool) -> Result<UploadStatus, String> {
    state.uploader.set_paused(paused);
    if let Ok(mut cfg) = state.config.lock() {
        cfg.google_upload_paused = paused;
        let _ = save_config(&cfg);
    }
    Ok(state.uploader.status())
}

#[tauri::command]
async fn google_photos_sign_in(state: State<'_, GalleryAppState>) -> Result<String, String> {
    state.uploader.start_oauth_loopback().await
}

#[tauri::command]
fn google_photos_sign_out(state: State<'_, GalleryAppState>) -> Result<UploadStatus, String> {
    clear_refresh_token()?;
    Ok(state.uploader.status())
}

fn handle_thumb_protocol(thumb_cache_dir: &PathBuf, uri_str: &str) -> Response<Vec<u8>> {
    let parsed = match Url::parse(uri_str) {
        Ok(u) => u,
        Err(_) => {
            return Response::builder()
                .status(400)
                .body(Vec::new())
                .unwrap();
        }
    };
    let mut target_path = None;
    let mut tier = ThumbTier::Large;
    let mut is_full = false;
    for (k, v) in parsed.query_pairs() {
        match k.as_ref() {
            "path" => target_path = Some(v.to_string()),
            "tier" => tier = ThumbTier::from_str(&v),
            "full" => is_full = v == "1" || v == "true",
            _ => {}
        }
    }
    let Some(raw_path) = target_path else {
        return Response::builder().status(400).body(Vec::new()).unwrap();
    };
    let p = PathBuf::from(&raw_path);
    if !p.is_file() || !scanner::is_supported_image(&p) {
        return Response::builder().status(404).body(Vec::new()).unwrap();
    }

    if is_full {
        match std::fs::read(&p) {
            Ok(bytes) => Response::builder()
                .status(200)
                .header("Content-Type", mime_for_path(&p))
                .header("Cache-Control", "max-age=60")
                .body(bytes)
                .unwrap(),
            Err(_) => Response::builder().status(500).body(Vec::new()).unwrap(),
        }
    } else {
        match get_or_generate_thumbnail(&p, tier, thumb_cache_dir) {
            Ok((bytes, mime)) => Response::builder()
                .status(200)
                .header("Content-Type", mime)
                .header("Cache-Control", "max-age=3600")
                .body(bytes)
                .unwrap(),
            Err(_) => Response::builder().status(500).body(Vec::new()).unwrap(),
        }
    }
}

pub fn run() {
    let cfg = load_config();
    let db = Arc::new(
        GalleryDb::open(&config::db_path()).unwrap_or_else(|_| {
            GalleryDb::open_in_memory().expect("in-memory sqlite fallback")
        }),
    );
    let uploader = Arc::new(GooglePhotosManager::new(
        Arc::clone(&db),
        cfg.google_client_id.clone(),
        cfg.google_client_secret.clone(),
        cfg.google_upload_paused,
    ));
    let thumb_cache_dir = freedesktop_thumb_base_dir();

    let recents_for_watch = cfg.phone_recents_folders.clone();
    let uploads_for_watch = cfg.upload_watch_folders.clone();
    let uploader_for_setup = Arc::clone(&uploader);
    let thumb_cache_for_proto = thumb_cache_dir.clone();

    let state = GalleryAppState {
        config: Mutex::new(cfg),
        db,
        trash_history: TrashHistory::default(),
        uploader,
        thumb_cache_dir,
        last_scan: Mutex::new(None),
        _watcher: Mutex::new(None),
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .register_asynchronous_uri_scheme_protocol("thumb", move |_ctx, req, responder| {
            let cache_dir = thumb_cache_for_proto.clone();
            let uri = req.uri().to_string();
            tauri::async_runtime::spawn_blocking(move || {
                let resp = handle_thumb_protocol(&cache_dir, &uri);
                responder.respond(resp);
            });
        })
        .manage(state)
        .setup(move |app| {
            let handle = app.handle().clone();
            uploader_for_setup.spawn_background_worker();
            ecosystem_ipc::start_gallery_ipc_server(handle.clone(), Arc::clone(&uploader_for_setup));
            if let Some(w) = watcher::start_folder_watchers(
                handle,
                recents_for_watch,
                uploads_for_watch,
                Arc::clone(&uploader_for_setup),
            ) {
                let st = app.state::<GalleryAppState>();
                if let Ok(mut g) = st._watcher.lock() {
                    *g = Some(w);
                };
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            save_gallery_config,
            scan_library,
            list_mounted_drives,
            scan_folder_on_demand,
            toggle_favorite,
            trash_files,
            undo_trash,
            scan_duplicates,
            pick_folder,
            cast_to_tv,
            copy_image_to_ecosystem,
            fetch_pc_theme,
            get_upload_status,
            set_upload_paused,
            google_photos_sign_in,
            google_photos_sign_out,
        ])
        .run(tauri::generate_context!())
        .expect("error while running ecosystem-gallery");
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb};

    #[test]
    fn thumb_protocol_serves_thumbnail_and_full_image() {
        let dir = std::env::temp_dir().join(format!("eco-gal-proto-{}", std::process::id()));
        let cache = dir.join("cache");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let src = dir.join("sample.png");
        let img = ImageBuffer::from_pixel(320, 200, Rgb([40u8, 120u8, 200u8]));
        img.save(&src).unwrap();

        let encoded = url::form_urlencoded::byte_serialize(src.to_string_lossy().as_bytes())
            .collect::<String>();

        let thumb_uri = format!("thumb://localhost/?path={}&tier=large", encoded);
        let thumb_resp = handle_thumb_protocol(&cache, &thumb_uri);
        assert_eq!(thumb_resp.status(), 200);
        assert_eq!(
            thumb_resp.headers().get("Content-Type").and_then(|v| v.to_str().ok()),
            Some("image/png")
        );
        assert!(!thumb_resp.body().is_empty());

        let full_uri = format!("thumb://localhost/?path={}&full=1", encoded);
        let full_resp = handle_thumb_protocol(&cache, &full_uri);
        assert_eq!(full_resp.status(), 200);
        assert_eq!(
            full_resp.headers().get("Content-Type").and_then(|v| v.to_str().ok()),
            Some("image/png")
        );
        assert!(full_resp.body().len() >= thumb_resp.body().len());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
