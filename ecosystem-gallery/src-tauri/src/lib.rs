pub mod commands;
pub mod config;
pub mod db;
pub mod drives;
pub mod duplicates;
pub mod ecosystem_ipc;
pub mod google_photos;
pub mod media_protocol;
pub mod pixel_media;
pub mod scanner;
pub mod thumbnails;
pub mod trash_ops;
pub mod video_meta;
pub mod watcher;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, UNIX_EPOCH};
use tauri::{http::Response, Emitter, Manager, State};
use url::Url;

use crate::config::{load_config, save_config, GalleryConfig};
use crate::db::{CachedVideoMeta, GalleryDb};
use crate::duplicates::DuplicateGroup;
use crate::google_photos::{clear_refresh_token, GooglePhotosManager, UploadStatus};
use crate::scanner::{ScanOptions, ScanResult};
use crate::thumbnails::{
    clear_cache, freedesktop_thumb_base_dir, get_cache_stats,
    get_or_generate_thumbnail_with_options, mime_for_path, prune_cache_to_limit, ThumbCacheStats,
    ThumbTier,
};
use crate::trash_ops::{move_to_trash, undo_last_trash, TrashHistory, TrashResult};
use crate::video_meta::{launch_external_player, probe_video_file, VideoMetadata};

pub struct GalleryAppState {
    pub config: Mutex<GalleryConfig>,
    pub db: Arc<GalleryDb>,
    pub trash_history: TrashHistory,
    pub uploader: Arc<GooglePhotosManager>,
    pub thumb_cache_dir: PathBuf,
    pub gen_video_thumbs: Arc<AtomicBool>,
    pub media_stream_base_url: String,
    pub pixel: Arc<pixel_media::PixelMediaManager>,
    pub initial_section: String,
    pub last_scan: Mutex<Option<ScanResult>>,
    pub _watcher: Mutex<Option<watcher::FolderWatcherHandle>>,
}

#[tauri::command]
fn get_initial_section(state: State<'_, GalleryAppState>) -> String {
    state.initial_section.clone()
}

#[tauri::command]
async fn sync_pixel_media(state: State<'_, GalleryAppState>) -> Result<pixel_media::PixelSyncResult, String> {
    Ok(state.pixel.sync_library().await)
}

#[tauri::command]
async fn save_pixel_media_to_pc(
    state: State<'_, GalleryAppState>,
    path: String,
) -> Result<String, String> {
    let (id, name) = pixel_media::parse_pixel_path(&path)
        .ok_or_else(|| "Not a Pixel media URI".to_string())?;
    state.pixel.save_to_pc(&id, &name).await
}

#[tauri::command]
fn get_config(state: State<'_, GalleryAppState>) -> GalleryConfig {
    state.config.lock().map(|c| c.clone()).unwrap_or_default()
}

#[tauri::command]
fn get_media_server_url(state: State<'_, GalleryAppState>) -> String {
    state.media_stream_base_url.clone()
}

#[tauri::command]
fn save_gallery_config(
    app: tauri::AppHandle,
    state: State<'_, GalleryAppState>,
    cfg: GalleryConfig,
) -> Result<GalleryConfig, String> {
    save_config(&cfg)?;
    state
        .uploader
        .update_credentials(cfg.google_client_id.clone(), cfg.google_client_secret.clone());
    state.uploader.set_paused(cfg.google_upload_paused);
    state
        .gen_video_thumbs
        .store(cfg.generate_video_thumbnails, Ordering::Relaxed);

    let watch_changed = {
        let mut g = state.config.lock().map_err(|_| "Lock poisoned".to_string())?;
        let changed = g.phone_recents_folders != cfg.phone_recents_folders
            || g.upload_watch_folders != cfg.upload_watch_folders;
        *g = cfg.clone();
        changed
    };

    if watch_changed {
        let new_watcher = watcher::start_folder_watchers(
            app,
            cfg.phone_recents_folders.clone(),
            cfg.upload_watch_folders.clone(),
            Arc::clone(&state.uploader),
        );
        if let Ok(mut w) = state._watcher.lock() {
            *w = new_watcher;
        }
    }

    if cfg.thumb_cache_limit_mb > 0 {
        let cache_dir = state.thumb_cache_dir.clone();
        let limit_mb = cfg.thumb_cache_limit_mb;
        tauri::async_runtime::spawn_blocking(move || {
            prune_cache_to_limit(&cache_dir, limit_mb);
        });
    }

    Ok(cfg)
}

#[tauri::command]
async fn scan_library(state: State<'_, GalleryAppState>) -> Result<ScanResult, String> {
    let (roots, recents, opts) = {
        let cfg = state.config.lock().map_err(|_| "Lock poisoned".to_string())?;
        (
            cfg.root_folders.clone(),
            cfg.phone_recents_folders.clone(),
            ScanOptions {
                recursive: cfg.recursive_scan,
                show_hidden: cfg.show_hidden_files,
                max_workers: cfg.max_workers,
                sort_order: cfg.sort_order.clone(),
            },
        )
    };
    let favs = state.db.list_favorites();
    let cached_video_meta = state.db.list_all_video_metadata();
    let res = tokio::task::spawn_blocking(move || {
        scanner::scan_folders_with_options(&roots, &recents, &favs, &cached_video_meta, &opts)
    })
    .await
    .map_err(|e| format!("Scan task failed: {}", e))?;
    let _ = state.db.sync_media_items(&res.items);
    if let Ok(mut last) = state.last_scan.lock() {
        *last = Some(res.clone());
    }
    Ok(res)
}

#[tauri::command]
fn get_memory_highlights(state: State<'_, GalleryAppState>) -> Vec<crate::db::MemoryHighlight> {
    let now = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    state.db.query_memory_highlights(now)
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
    let (recents, opts) = state
        .config
        .lock()
        .map(|c| {
            (
                c.phone_recents_folders.clone(),
                ScanOptions {
                    recursive: c.recursive_scan,
                    show_hidden: c.show_hidden_files,
                    max_workers: c.max_workers,
                    sort_order: c.sort_order.clone(),
                },
            )
        })
        .unwrap_or_else(|_| (Vec::new(), ScanOptions::default()));
    let favs = state.db.list_favorites();
    let cached_video_meta = state.db.list_all_video_metadata();
    tokio::task::spawn_blocking(move || {
        scanner::scan_folders_with_options(&[target], &recents, &favs, &cached_video_meta, &opts)
    })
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
    let res = move_to_trash(&paths, &state.trash_history);
    if !res.trashed.is_empty() {
        let trashed_set: std::collections::HashSet<&str> =
            res.trashed.iter().map(|s| s.as_str()).collect();
        if let Ok(mut last) = state.last_scan.lock() {
            if let Some(ref mut scan) = *last {
                scan.items.retain(|i| !trashed_set.contains(i.path.as_str()));
            }
        }
    }
    res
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

fn pick_folder_cli_fallback() -> Option<String> {
    use std::process::{Command, Stdio};

    let home = dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("/"))
        .to_string_lossy()
        .to_string();

    if let Ok(out) = Command::new("kdialog")
        .args(["--getexistingdirectory", &home, "--title", "Choose Gallery Folder"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    {
        if out.status.success() {
            let trimmed = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
            return None;
        }
        // User clicked Cancel in kdialog (exit code 1)
        if out.status.code() == Some(1) {
            return None;
        }
    }

    if let Ok(out) = Command::new("zenity")
        .args([
            "--file-selection",
            "--directory",
            "--title=Choose Gallery Folder",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    {
        if out.status.success() {
            let trimmed = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }

    None
}

#[tauri::command]
async fn pick_folder(app: tauri::AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::{DialogExt, FilePath};

    let started = Instant::now();
    let (tx, rx) = tokio::sync::oneshot::channel::<Option<FilePath>>();
    app.dialog()
        .file()
        .set_title("Choose Gallery Folder")
        .pick_folder(move |fp| {
            let _ = tx.send(fp);
        });
    let elapsed_ms = || started.elapsed().as_millis();
    match rx.await {
        Ok(Some(FilePath::Path(p))) => Ok(Some(p.to_string_lossy().to_string())),
        Ok(Some(FilePath::Url(u))) => Ok(u
            .to_file_path()
            .ok()
            .map(|p| p.to_string_lossy().to_string())),
        Ok(None) if elapsed_ms() < 60 => {
            // Typical silent portal failure on KDE Wayland: fall back to kdialog/zenity
            tokio::task::spawn_blocking(pick_folder_cli_fallback)
                .await
                .map_err(|e| format!("Fallback folder picker failed: {}", e))
        }
        Ok(None) => Ok(None),
        Err(_) => tokio::task::spawn_blocking(pick_folder_cli_fallback)
            .await
            .map_err(|e| format!("Fallback folder picker failed: {}", e)),
    }
}

#[tauri::command]
async fn probe_video_metadata(
    state: State<'_, GalleryAppState>,
    path: String,
) -> Result<VideoMetadata, String> {
    let p = PathBuf::from(&path);
    let meta_fs = std::fs::metadata(&p).map_err(|e| format!("Stat failed: {}", e))?;
    let size = meta_fs.len();
    let mtime = meta_fs
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    if let Some(cached) = state.db.get_video_metadata(&path, size, mtime) {
        return Ok(VideoMetadata {
            path,
            duration_secs: cached.duration_secs,
            width: cached.width,
            height: cached.height,
            codec: cached.codec,
        });
    }

    let p_clone = p.clone();
    let probed = tokio::task::spawn_blocking(move || probe_video_file(&p_clone))
        .await
        .map_err(|e| format!("Probe task failed: {}", e))??;

    let _ = state.db.upsert_video_metadata(
        &path,
        &CachedVideoMeta {
            size,
            mtime,
            duration_secs: probed.duration_secs,
            width: probed.width,
            height: probed.height,
            codec: probed.codec.clone(),
        },
    );

    if let Ok(mut last) = state.last_scan.lock() {
        if let Some(ref mut scan) = *last {
            if let Some(item) = scan.items.iter_mut().find(|i| i.path == path) {
                item.duration_secs = probed.duration_secs;
                if probed.width > 0 {
                    item.width = probed.width;
                }
                if probed.height > 0 {
                    item.height = probed.height;
                }
                item.video_codec = probed.codec.clone();
            }
        }
    }

    Ok(probed)
}

#[tauri::command]
async fn open_in_external_player(
    state: State<'_, GalleryAppState>,
    path: String,
    player: Option<String>,
) -> Result<String, String> {
    let resolved = if let Some((id, name)) = pixel_media::parse_pixel_path(&path) {
        state.pixel.materialize_local_file(&id, &name).await?
    } else {
        PathBuf::from(path)
    };
    let preferred = player.unwrap_or_else(|| {
        state
            .config
            .lock()
            .map(|c| c.preferred_video_player.clone())
            .unwrap_or_else(|_| "mpv".to_string())
    });
    launch_external_player(&resolved, &preferred)
}

#[tauri::command]
fn get_thumb_cache_stats(state: State<'_, GalleryAppState>) -> ThumbCacheStats {
    get_cache_stats(&state.thumb_cache_dir)
}

#[tauri::command]
async fn clear_thumb_cache(state: State<'_, GalleryAppState>) -> Result<ThumbCacheStats, String> {
    let dir = state.thumb_cache_dir.clone();
    tokio::task::spawn_blocking(move || clear_cache(&dir))
        .await
        .map_err(|e| format!("Clear cache task failed: {}", e))?
}

#[tauri::command]
fn get_ecosystem_status() -> ecosystem_ipc::EcosystemStatus {
    ecosystem_ipc::check_ecosystem_status()
}

#[tauri::command]
async fn cast_to_tv(state: State<'_, GalleryAppState>, path: String) -> Result<String, String> {
    let resolved = if let Some((id, name)) = pixel_media::parse_pixel_path(&path) {
        state
            .pixel
            .materialize_local_file(&id, &name)
            .await?
            .to_string_lossy()
            .to_string()
    } else {
        path
    };
    tokio::task::spawn_blocking(move || ecosystem_ipc::cast_image_via_pc_hub(&resolved))
        .await
        .map_err(|e| format!("Cast task failed: {}", e))?
}

#[tauri::command]
fn stop_tv_cast() -> Result<String, String> {
    ecosystem_ipc::stop_tv_cast_via_pc_hub()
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
async fn google_photos_sign_in(
    app: tauri::AppHandle,
    state: State<'_, GalleryAppState>,
    client_id: Option<String>,
    client_secret: Option<String>,
) -> Result<String, String> {
    if client_id.is_some() || client_secret.is_some() {
        let updated = {
            let mut cfg = state.config.lock().map_err(|_| "Lock poisoned".to_string())?;
            if let Some(id) = client_id {
                cfg.google_client_id = id.trim().to_string();
            }
            if let Some(sec) = client_secret {
                cfg.google_client_secret = sec.trim().to_string();
            }
            cfg.clone()
        };
        let _ = save_config(&updated);
        state.uploader.update_credentials(
            updated.google_client_id,
            updated.google_client_secret,
        );
    }

    let res = state.uploader.start_oauth_loopback().await;
    let _ = app.emit("gallery:upload-status", state.uploader.status());
    res
}

#[tauri::command]
fn google_photos_sign_out(state: State<'_, GalleryAppState>) -> Result<UploadStatus, String> {
    clear_refresh_token()?;
    Ok(state.uploader.status())
}

fn handle_thumb_protocol(
    thumb_cache_dir: &PathBuf,
    uri_str: &str,
    allow_video_thumbs: bool,
) -> Response<Vec<u8>> {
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
    if !p.is_file() || !scanner::is_supported_media(&p) {
        return Response::builder().status(404).body(Vec::new()).unwrap();
    }

    if is_full {
        if scanner::is_supported_video(&p) {
            return Response::builder().status(400).body(Vec::new()).unwrap();
        }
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
        match get_or_generate_thumbnail_with_options(&p, tier, thumb_cache_dir, allow_video_thumbs)
        {
            Ok((bytes, mime)) => Response::builder()
                .status(200)
                .header("Content-Type", mime)
                .header("Cache-Control", "max-age=3600")
                .body(bytes)
                .unwrap(),
            Err(_) => Response::builder().status(404).body(Vec::new()).unwrap(),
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
    let gen_video_thumbs = Arc::new(AtomicBool::new(cfg.generate_video_thumbnails));
    let pixel = Arc::new(pixel_media::PixelMediaManager::new(&thumb_cache_dir));
    let initial_section = if std::env::args().any(|a| a == "--pixel") {
        "pixel".to_string()
    } else {
        "library".to_string()
    };

    let recents_for_watch = cfg.phone_recents_folders.clone();
    let uploads_for_watch = cfg.upload_watch_folders.clone();
    let uploader_for_setup = Arc::clone(&uploader);
    let thumb_cache_for_proto = thumb_cache_dir.clone();
    let gen_video_for_proto = Arc::clone(&gen_video_thumbs);
    let pixel_for_proto = Arc::clone(&pixel);

    let media_server = media_protocol::MediaHttpServer::start(Arc::clone(&pixel))
        .expect("failed to start loopback media HTTP server");
    let media_stream_base_url = media_server.base_stream_url();

    let state = GalleryAppState {
        config: Mutex::new(cfg),
        db,
        trash_history: TrashHistory::default(),
        uploader,
        thumb_cache_dir,
        gen_video_thumbs,
        media_stream_base_url,
        pixel,
        initial_section,
        last_scan: Mutex::new(None),
        _watcher: Mutex::new(None),
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .register_asynchronous_uri_scheme_protocol("thumb", move |_ctx, req, responder| {
            let cache_dir = thumb_cache_for_proto.clone();
            let allow_video = gen_video_for_proto.load(Ordering::Relaxed);
            let px = Arc::clone(&pixel_for_proto);
            let uri = req.uri().to_string();
            let parsed_pixel = Url::parse(&uri).ok().and_then(|u| {
                let mut target = None;
                let mut is_full = false;
                for (k, v) in u.query_pairs() {
                    if k == "path" {
                        target = Some(v.to_string());
                    } else if k == "full" {
                        is_full = v == "1" || v == "true";
                    }
                }
                let p = target?;
                let (id, name) = pixel_media::parse_pixel_path(&p)?;
                Some((id, name, is_full))
            });
            if let Some((id, name, is_full)) = parsed_pixel {
                tauri::async_runtime::spawn(async move {
                    let result = if is_full {
                        px.get_full_image_bytes(&id, &name).await
                    } else {
                        px.get_thumbnail(&id).await
                    };
                    let resp = match result {
                        Ok((bytes, mime)) => Response::builder()
                            .status(200)
                            .header("Content-Type", mime)
                            .header("Cache-Control", "max-age=3600")
                            .body(bytes)
                            .unwrap(),
                        Err(_) => Response::builder().status(404).body(Vec::new()).unwrap(),
                    };
                    responder.respond(resp);
                });
            } else {
                tauri::async_runtime::spawn_blocking(move || {
                    let resp = handle_thumb_protocol(&cache_dir, &uri, allow_video);
                    responder.respond(resp);
                });
            }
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
            get_initial_section,
            sync_pixel_media,
            save_pixel_media_to_pc,
            get_media_server_url,
            save_gallery_config,
            scan_library,
            list_mounted_drives,
            scan_folder_on_demand,
            toggle_favorite,
            trash_files,
            undo_trash,
            scan_duplicates,
            pick_folder,
            probe_video_metadata,
            open_in_external_player,
            get_thumb_cache_stats,
            clear_thumb_cache,
            get_ecosystem_status,
            get_memory_highlights,
            commands::clipboard::copy_media_to_clipboard,
            commands::edit::estimate_edited_image,
            commands::edit::save_edited_image,
            commands::edit::copy_edited_image_to_clipboard,
            cast_to_tv,
            stop_tv_cast,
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
        let thumb_resp = handle_thumb_protocol(&cache, &thumb_uri, true);
        assert_eq!(thumb_resp.status(), 200);
        assert_eq!(
            thumb_resp.headers().get("Content-Type").and_then(|v| v.to_str().ok()),
            Some("image/png")
        );
        assert!(!thumb_resp.body().is_empty());

        let full_uri = format!("thumb://localhost/?path={}&full=1", encoded);
        let full_resp = handle_thumb_protocol(&cache, &full_uri, true);
        assert_eq!(full_resp.status(), 200);
        assert_eq!(
            full_resp.headers().get("Content-Type").and_then(|v| v.to_str().ok()),
            Some("image/png")
        );
        assert!(full_resp.body().len() >= thumb_resp.body().len());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
