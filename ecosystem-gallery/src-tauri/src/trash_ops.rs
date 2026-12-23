use serde::Serialize;
use std::path::Path;
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize)]
pub struct TrashResult {
    pub trashed: Vec<String>,
    pub errors: Vec<String>,
}

#[derive(Default)]
pub struct TrashHistory {
    last_batch: Mutex<Vec<String>>,
}

impl TrashHistory {
    pub fn record_batch(&self, paths: Vec<String>) {
        if let Ok(mut g) = self.last_batch.lock() {
            *g = paths;
        }
    }

    pub fn last_batch(&self) -> Vec<String> {
        self.last_batch
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
}

/// Safely moves files to the Freedesktop Trash (never unlinks permanently).
pub fn move_to_trash(paths: &[String], history: &TrashHistory) -> TrashResult {
    let mut trashed = Vec::new();
    let mut errors = Vec::new();

    for raw in paths {
        let p = Path::new(raw);
        if !p.exists() {
            errors.push(format!("Not found: {}", raw));
            continue;
        }
        match trash::delete(p) {
            Ok(()) => trashed.push(raw.clone()),
            Err(e) => errors.push(format!("{}: {}", raw, e)),
        }
    }

    if !trashed.is_empty() {
        history.record_batch(trashed.clone());
    }
    TrashResult { trashed, errors }
}

/// Attempts to restore the most recent trashed batch using Freedesktop trash info (Linux).
#[cfg(target_os = "linux")]
pub fn undo_last_trash(history: &TrashHistory) -> Result<Vec<String>, String> {
    use trash::os_limited;

    let targets = history.last_batch();
    if targets.is_empty() {
        return Err("Nothing to restore from this session.".to_string());
    }
    let items = os_limited::list().map_err(|e| format!("Failed to list trash: {}", e))?;
    let mut matched = Vec::new();
    let mut restored_paths = Vec::new();
    for item in items {
        let orig = item.original_path().to_string_lossy().to_string();
        if targets.iter().any(|t| t == &orig) {
            restored_paths.push(orig);
            matched.push(item);
        }
    }
    if matched.is_empty() {
        return Err("Trashed items could not be matched for restore.".to_string());
    }
    os_limited::restore_all(matched).map_err(|e| format!("Restore failed: {}", e))?;
    history.record_batch(Vec::new());
    Ok(restored_paths)
}

#[cfg(not(target_os = "linux"))]
pub fn undo_last_trash(_history: &TrashHistory) -> Result<Vec<String>, String> {
    Err("Undo restore is only supported on Linux Freedesktop Trash.".to_string())
}
