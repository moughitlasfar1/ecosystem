use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path as StdPath, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::io::AsyncWriteExt;
use tower::ServiceExt;
use tower_http::services::ServeFile;
use uuid::Uuid;

use crate::pairing::{PairingManager, SessionTokenStore};
use crate::tv_adb_bridge::{self, DeviceTarget};

/// Maximum allowed single file upload size (512 MiB).
pub const MAX_UPLOAD_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Default)]
pub struct MediaRegistry {
    files: Arc<Mutex<HashMap<String, PathBuf>>>,
}

#[derive(Clone)]
pub struct MediaServerState {
    pub registry: MediaRegistry,
    pub pairing: Arc<PairingManager>,
    pub sessions: Arc<SessionTokenStore>,
    pub upload_dir: PathBuf,
    pub max_upload_bytes: u64,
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
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".to_string());
    let dir = PathBuf::from(home).join("Downloads").join("Ecosystem");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn list_received_files() -> Vec<SharedFileEntry> {
    list_received_files_in(&received_dir())
}

pub fn list_received_files_in(dir: &StdPath) -> Vec<SharedFileEntry> {
    let Ok(entries) = std::fs::read_dir(dir) else {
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
    let base = StdPath::new(name)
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

/// Atomically creates a brand-new file in `dir`, appending ` (1)`, ` (2)`, ... if `filename`
/// already exists so uploads can never silently clobber existing files.
async fn create_unique_file(
    dir: &StdPath,
    filename: &str,
) -> Result<(String, PathBuf, tokio::fs::File), std::io::Error> {
    let _ = tokio::fs::create_dir_all(dir).await;
    let stem = StdPath::new(filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let ext = StdPath::new(filename)
        .extension()
        .and_then(|e| e.to_str());

    for idx in 0..1000u32 {
        let candidate_name = if idx == 0 {
            filename.to_string()
        } else if let Some(ext_str) = ext {
            format!("{} ({}).{}", stem, idx, ext_str)
        } else {
            format!("{} ({})", stem, idx)
        };
        let candidate_path = dir.join(&candidate_name);
        match tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate_path)
            .await
        {
            Ok(file) => return Ok((candidate_name, candidate_path, file)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }

    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "Too many colliding filenames",
    ))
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

/// Rejects browser-originated requests, validates the `Authorization: Bearer <token>` header,
/// and enforces per-device `files` permission from `PairingManager`.
fn authorize_request(
    headers: &HeaderMap,
    sessions: &SessionTokenStore,
    pairing: &PairingManager,
) -> Result<String, (StatusCode, &'static str)> {
    if headers.contains_key(header::ORIGIN) {
        return Err((StatusCode::FORBIDDEN, "Browser Origin not permitted"));
    }
    let auth_header = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .ok_or((StatusCode::UNAUTHORIZED, "Missing Authorization header"))?;
    let token = auth_header
        .strip_prefix("Bearer ")
        .ok_or((StatusCode::UNAUTHORIZED, "Expected Bearer token"))?;
    let device_id = sessions
        .validate(token)
        .ok_or((StatusCode::UNAUTHORIZED, "Invalid or expired session token"))?;

    let perms = pairing
        .peer_permissions(&device_id)
        .ok_or((StatusCode::UNAUTHORIZED, "Peer revoked or unpaired"))?;
    if !perms.files {
        return Err((StatusCode::FORBIDDEN, "File permission disabled for this device"));
    }
    Ok(device_id)
}

pub fn build_media_router(state: MediaServerState) -> Router {
    Router::new()
        .route("/media/:token", get(serve_media_token))
        .route("/upload", post(handle_file_upload))
        .route("/files", get(handle_list_files))
        .route("/downloads/:name", get(serve_received_file))
        .with_state(state)
}

pub async fn start_media_server(
    port: u16,
    registry: MediaRegistry,
    pairing: Arc<PairingManager>,
    sessions: Arc<SessionTokenStore>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let upload_dir = received_dir();
    let app = build_media_router(MediaServerState {
        registry,
        pairing,
        sessions,
        upload_dir,
        max_upload_bytes: MAX_UPLOAD_BYTES,
    });

    let addr = format!("0.0.0.0:{}", port);
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    println!(
        "[Ecosystem][Media/Files] Authenticated LAN HTTP server listening on {}",
        addr
    );
    axum::serve(listener, app).await?;
    Ok(())
}

async fn serve_media_token(
    Path(token): Path<String>,
    State(state): State<MediaServerState>,
    headers: HeaderMap,
    req: axum::extract::Request,
) -> impl IntoResponse {
    if headers.contains_key(header::ORIGIN) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(file_path) = state.registry.resolve(&token) else {
        return StatusCode::NOT_FOUND.into_response();
    };

    match ServeFile::new(file_path).oneshot(req).await {
        Ok(res) => res.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn handle_list_files(
    State(state): State<MediaServerState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if let Err(err) = authorize_request(&headers, &state.sessions, &state.pairing) {
        return err.into_response();
    }
    Json(list_received_files_in(&state.upload_dir)).into_response()
}

async fn serve_received_file(
    Path(name): Path<String>,
    State(state): State<MediaServerState>,
    headers: HeaderMap,
    req: axum::extract::Request,
) -> impl IntoResponse {
    if let Err(err) = authorize_request(&headers, &state.sessions, &state.pairing) {
        return err.into_response();
    }
    let safe = sanitize_filename(&name);
    let path = state.upload_dir.join(safe);
    if !path.is_file() {
        return StatusCode::NOT_FOUND.into_response();
    }
    match ServeFile::new(path).oneshot(req).await {
        Ok(res) => res.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn handle_file_upload(
    State(state): State<MediaServerState>,
    headers: HeaderMap,
    Query(query): Query<UploadQuery>,
    body: Body,
) -> impl IntoResponse {
    if let Err(err) = authorize_request(&headers, &state.sessions, &state.pairing) {
        return err.into_response();
    }

    if let Some(cl) = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
    {
        if cl > state.max_upload_bytes {
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                format!("Upload exceeds {} byte limit", state.max_upload_bytes),
            )
                .into_response();
        }
    }

    let requested_name = sanitize_filename(&query.name);
    let (saved_name, dest, mut file) = match create_unique_file(&state.upload_dir, &requested_name).await {
        Ok(tuple) => tuple,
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
                total_bytes = total_bytes.saturating_add(bytes.len() as u64);
                if total_bytes > state.max_upload_bytes {
                    drop(file);
                    let _ = tokio::fs::remove_file(&dest).await;
                    return (
                        StatusCode::PAYLOAD_TOO_LARGE,
                        format!("Upload exceeds {} byte limit", state.max_upload_bytes),
                    )
                        .into_response();
                }
                if let Err(err) = file.write_all(&bytes).await {
                    drop(file);
                    let _ = tokio::fs::remove_file(&dest).await;
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        format!("Write failed: {}", err),
                    )
                        .into_response();
                }
            }
            Err(err) => {
                drop(file);
                let _ = tokio::fs::remove_file(&dest).await;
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
        saved_name,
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
        "filename": saved_name,
        "size_bytes": total_bytes,
        "saved_path": dest.to_string_lossy(),
        "forwarded": forwarded,
    }))
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pairing::PeerPermissions;
    use axum::http::Request;

    fn test_router(max_bytes: u64) -> (Router, Arc<PairingManager>, Arc<SessionTokenStore>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("eco-http-test-{}", Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&dir);
        let pairing = Arc::new(PairingManager::new_in_dir(dir.join("cfg")));
        pairing.commit_paired_peer(
            "phone-1".into(),
            "Pixel".into(),
            "phone".into(),
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into(),
            "0000000000000000".into(),
            1,
            PeerPermissions::default(),
        );
        let sessions = Arc::new(SessionTokenStore::new());
        let app = build_media_router(MediaServerState {
            registry: MediaRegistry::default(),
            pairing: Arc::clone(&pairing),
            sessions: Arc::clone(&sessions),
            upload_dir: dir.clone(),
            max_upload_bytes: max_bytes,
        });
        (app, pairing, sessions, dir)
    }

    #[tokio::test]
    async fn unauthenticated_browser_origin_and_file_permission_checks() {
        let (app, pairing, sessions, dir) = test_router(1024);
        let token = sessions.issue("phone-1");

        // Missing Authorization -> 401
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/files")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

        // Browser Origin even with valid Bearer token -> 403
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/files")
                    .header(header::AUTHORIZATION, format!("Bearer {}", token))
                    .header(header::ORIGIN, "https://evil.example")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        // Disabling per-device `files` permission -> 403
        pairing.update_peer_permissions(
            "phone-1",
            PeerPermissions {
                input: true,
                clipboard: true,
                files: false,
            },
        );
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/files")
                    .header(header::AUTHORIZATION, format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        // Re-enabling `files` -> 200 and no wildcard CORS header
        pairing.update_peer_permissions("phone-1", PeerPermissions::default());
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/files")
                    .header(header::AUTHORIZATION, format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert!(!res.headers().contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn upload_enforces_size_limit_and_never_overwrites() {
        let (app, _pairing, sessions, dir) = test_router(16);
        let token = sessions.issue("phone-1");

        // Oversized upload -> 413 and no file created
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/upload?name=big.bin&target=pc")
                    .header(header::AUTHORIZATION, format!("Bearer {}", token))
                    .body(Body::from(vec![b'A'; 32]))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert!(!dir.join("big.bin").exists());

        // First upload succeeds as note.txt
        let res1 = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/upload?name=note.txt&target=pc")
                    .header(header::AUTHORIZATION, format!("Bearer {}", token))
                    .body(Body::from("first"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res1.status(), StatusCode::OK);

        // Second upload with same name creates `note (1).txt` instead of clobbering
        let res2 = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/upload?name=note.txt&target=pc")
                    .header(header::AUTHORIZATION, format!("Bearer {}", token))
                    .body(Body::from("second"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res2.status(), StatusCode::OK);
        assert_eq!(std::fs::read_to_string(dir.join("note.txt")).unwrap(), "first");
        assert_eq!(
            std::fs::read_to_string(dir.join("note (1).txt")).unwrap(),
            "second"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
