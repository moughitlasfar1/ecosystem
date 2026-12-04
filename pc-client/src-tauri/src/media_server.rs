use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::StatusCode,
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::io::AsyncWriteExt;
use tower::ServiceExt;
use tower_http::cors::CorsLayer;
use tower_http::services::ServeFile;
use uuid::Uuid;

use crate::tv_adb_bridge::{self, DeviceTarget};

#[derive(Clone, Default)]
pub struct MediaRegistry {
    files: Arc<Mutex<HashMap<String, PathBuf>>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SharedFileEntry {
    pub name: String,
    pub size_bytes: u64,
    pub modified_ms: u64,
    pub path: String,
}

#[derive(Deserialize)]
struct UploadQuery {
    name: String,
    #[serde(default = "default_target")]
    target: String,
}

fn default_target() -> String {
    "pc".to_string()
}

pub fn received_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    let dir = PathBuf::from(home).join("Downloads").join("Ecosystem");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn list_received_files() -> Vec<SharedFileEntry> {
    let dir = received_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let modified_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        items.push(SharedFileEntry {
            name: entry.file_name().to_string_lossy().to_string(),
            size_bytes: meta.len(),
            modified_ms,
            path: path.to_string_lossy().to_string(),
        });
    }
    items.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms));
    items.truncate(30);
    items
}

fn sanitize_filename(name: &str) -> String {
    let base = std::path::Path::new(name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file.bin");
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        format!("file-{}.bin", Uuid::new_v4())
    } else {
        cleaned
    }
}

impl MediaRegistry {
    pub fn register_file(&self, path: PathBuf) -> String {
        let token = Uuid::new_v4().to_string();
        if let Ok(mut map) = self.files.lock() {
            map.insert(token.clone(), path);
        }
        token
    }

    pub fn resolve(&self, token: &str) -> Option<PathBuf> {
        self.files
            .lock()
            .ok()
            .and_then(|map| map.get(token).cloned())
    }
}

/// Starts the LAN HTTP media & file-transfer server on `:8901`:
/// - `GET  /media/:token`        -> streams registered local PC files (HTTP Range supported)
/// - `POST /upload?name=&target=` -> streams raw uploads from Phone/TV straight to `~/Downloads/Ecosystem/`
///                                   (and forwards straight to Android TV when `target=tv`)
/// - `GET  /files`               -> lists available files in `~/Downloads/Ecosystem/`
/// - `GET  /downloads/:name`     -> downloads a file from `~/Downloads/Ecosystem/`
pub async fn start_media_server(
    port: u16,
    registry: MediaRegistry,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let _ = received_dir();
    let app = Router::new()
        .route("/media/:token", get(serve_media_token))
        .route("/upload", post(handle_file_upload))
        .route("/files", get(handle_list_files))
        .route("/downloads/:name", get(serve_received_file))
        .layer(CorsLayer::permissive())
        .with_state(registry);

    let addr = format!("0.0.0.0:{}", port);
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    println!(
        "[Ecosystem][Media/Files] LAN HTTP streaming & file-transfer server listening on {}",
        addr
    );
    axum::serve(listener, app).await?;
    Ok(())
}

async fn serve_media_token(
    Path(token): Path<String>,
    State(registry): State<MediaRegistry>,
    req: axum::extract::Request,
) -> impl IntoResponse {
    let Some(file_path) = registry.resolve(&token) else {
        return StatusCode::NOT_FOUND.into_response();
    };

    match ServeFile::new(file_path).oneshot(req).await {
        Ok(res) => res.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn handle_list_files() -> impl IntoResponse {
    Json(list_received_files())
}

async fn serve_received_file(
    Path(name): Path<String>,
    req: axum::extract::Request,
) -> impl IntoResponse {
    let safe = sanitize_filename(&name);
    let path = received_dir().join(safe);
    if !path.is_file() {
        return StatusCode::NOT_FOUND.into_response();
    }
    match ServeFile::new(path).oneshot(req).await {
        Ok(res) => res.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn handle_file_upload(
    Query(query): Query<UploadQuery>,
    body: Body,
) -> impl IntoResponse {
    let safe_name = sanitize_filename(&query.name);
    let dest = received_dir().join(&safe_name);

    let mut file = match tokio::fs::File::create(&dest).await {
        Ok(f) => f,
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Failed to create file: {}", err),
            )
                .into_response();
        }
    };

    let mut stream = body.into_data_stream();
    let mut total_bytes: u64 = 0;

    while let Some(chunk_res) = stream.next().await {
        match chunk_res {
            Ok(bytes) => {
                total_bytes += bytes.len() as u64;
                if let Err(err) = file.write_all(&bytes).await {
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        format!("Write failed: {}", err),
                    )
                        .into_response();
                }
            }
            Err(err) => {
                return (
                    StatusCode::BAD_REQUEST,
                    format!("Stream read failed: {}", err),
                )
                    .into_response();
            }
        }
    }

    let _ = file.flush().await;
    drop(file);

    println!(
        "[Ecosystem][Files] Received '{}' ({} bytes) -> {}",
        safe_name,
        total_bytes,
        dest.display()
    );

    let mut forwarded = None;
    if query.target.eq_ignore_ascii_case("tv") {
        let path_str = dest.to_string_lossy().to_string();
        match tokio::task::spawn_blocking(move || {
            tv_adb_bridge::push_file_to_device(DeviceTarget::Tv, &path_str)
        })
        .await
        {
            Ok(Ok(msg)) => forwarded = Some(msg),
            Ok(Err(err)) => {
                return (
                    StatusCode::BAD_GATEWAY,
                    format!("Saved on PC, but TV forward failed: {}", err),
                )
                    .into_response();
            }
            Err(err) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("TV forward task failed: {}", err),
                )
                    .into_response();
            }
        }
    }

    Json(serde_json::json!({
        "status": "ok",
        "filename": safe_name,
        "size_bytes": total_bytes,
        "saved_path": dest.to_string_lossy(),
        "forwarded": forwarded,
    }))
    .into_response()
}
