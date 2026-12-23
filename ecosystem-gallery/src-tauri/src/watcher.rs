use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::Emitter;

use crate::google_photos::GooglePhotosManager;
use crate::scanner::is_supported_image;

pub struct FolderWatcherHandle {
    _watcher: RecommendedWatcher,
}

/// Watches Phone Recents folders (emitting `gallery:recents-updated`) and optional Google Photos
/// upload watch folders (enqueueing new/modified images into the uploader worker).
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

    let last_emit = Arc::new(std::sync::Mutex::new(Instant::now() - Duration::from_secs(10)));
    let last_emit_cb = Arc::clone(&last_emit);

    let mut watcher = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
        let Ok(event) = res else {
            return;
        };
        if !matches!(event.kind, EventKind::Create(_) | EventKind::Modify(_)) {
            return;
        }
        let mut saw_recent = false;
        for path in event.paths {
            if !is_supported_image(&path) {
                continue;
            }
            if recents_roots.iter().any(|r| path.starts_with(r)) {
                saw_recent = true;
            }
            if upload_roots.iter().any(|r| path.starts_with(r)) {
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
