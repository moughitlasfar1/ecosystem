use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::Emitter;

use crate::google_photos::GooglePhotosManager;
use crate::scanner::{is_supported_image, is_supported_media, is_supported_video};

pub struct FolderWatcherHandle {
    _watcher: RecommendedWatcher,
}

#[derive(Debug, Clone, Serialize)]
pub struct PixelDropPayload {
    pub path: String,
    pub name: String,
    pub kind: String, // "image" | "video"
}

/// Watches Phone Recents folders (emitting `gallery:recents-updated` and per-file
/// `gallery:pixel-drop` events with 3s dedup) and Google Photos upload watch folders.
pub fn start_folder_watchers(
    app: tauri::AppHandle,
    recents_folders: Vec<String>,
    upload_folders: Vec<String>,
    uploader: Arc<GooglePhotosManager>,
) -> Option<FolderWatcherHandle> {
    let recents_roots: Vec<PathBuf> = recents_folders
        .iter()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .collect();
    let upload_roots: Vec<PathBuf> = upload_folders
        .iter()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .collect();

    let last_emit = Arc::new(Mutex::new(Instant::now() - Duration::from_secs(10)));
    let last_emit_cb = Arc::clone(&last_emit);
    let recent_drops: Arc<Mutex<HashMap<PathBuf, Instant>>> = Arc::new(Mutex::new(HashMap::new()));
    let recent_drops_cb = Arc::clone(&recent_drops);

    let mut watcher = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
        let Ok(event) = res else {
            return;
        };
        if !matches!(event.kind, EventKind::Create(_) | EventKind::Modify(_)) {
            return;
        }
        let mut saw_recent = false;
        for path in event.paths {
            if !is_supported_media(&path) {
                continue;
            }
            if recents_roots.iter().any(|r| path.starts_with(r)) {
                saw_recent = true;
                if let Ok(meta) = std::fs::metadata(&path) {
                    if meta.is_file() && meta.len() > 0 {
                        let should_drop = recent_drops_cb
                            .lock()
                            .map(|mut map| {
                                map.retain(|_, t| t.elapsed() < Duration::from_secs(30));
                                match map.get(&path) {
                                    Some(prev) if prev.elapsed() < Duration::from_secs(3) => false,
                                    _ => {
                                        map.insert(path.clone(), Instant::now());
                                        true
                                    }
                                }
                            })
                            .unwrap_or(false);
                        if should_drop {
                            let name = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("media")
                                .to_string();
                            let kind = if is_supported_video(&path) {
                                "video"
                            } else {
                                "image"
                            }
                            .to_string();
                            let _ = app.emit(
                                "gallery:pixel-drop",
                                PixelDropPayload {
                                    path: path.to_string_lossy().to_string(),
                                    name,
                                    kind,
                                },
                            );
                        }
                    }
                }
            }
            if is_supported_image(&path) && upload_roots.iter().any(|r| path.starts_with(r)) {
                uploader.enqueue_path(path);
            }
        }
        if saw_recent {
            let should_emit = last_emit_cb
                .lock()
                .map(|mut t| {
                    if t.elapsed() >= Duration::from_millis(450) {
                        *t = Instant::now();
                        true
                    } else {
                        false
                    }
                })
                .unwrap_or(false);
            if should_emit {
                let _ = app.emit("gallery:recents-updated", true);
            }
        }
    })
    .ok()?;

    for folder in recents_folders.iter().chain(upload_folders.iter()) {
        let p = PathBuf::from(folder);
        if p.exists() {
            let _ = watcher.watch(&p, RecursiveMode::Recursive);
        }
    }

    Some(FolderWatcherHandle { _watcher: watcher })
}
