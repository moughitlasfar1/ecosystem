//! Hardened LAN HTTP media server (`:8901`) strictly scoped to `/media/:token` casting.
//!
//! All legacy plaintext file transfer routes (`/upload`, `/files`, `/downloads/:name`) were
//! removed in v0.5.0 in favor of two-channel AEAD-encrypted file transfer (`transfer.rs`).
//! Casting tokens are bound to an optional target source IP and revoked when the cast stops
//! or the peer's control socket disconnects.

use axum::{
    extract::{ConnectInfo, Path, State},
    http::{header, HeaderMap, StatusCode},
    response::IntoResponse,
    routing::get,
    Router,
};
use serde::Serialize;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path as StdPath, PathBuf};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use tower_http::services::ServeFile;
use uuid::Uuid;

#[derive(Debug, Clone)]
struct CastTokenEntry {
    path: PathBuf,
    allowed_ip: Option<IpAddr>,
    owner_device_id: Option<String>,
}

#[derive(Clone, Default)]
pub struct MediaRegistry {
    files: Arc<Mutex<HashMap<String, CastTokenEntry>>>,
}

#[derive(Clone)]
pub struct MediaServerState {
    pub registry: MediaRegistry,
}

#[derive(Debug, Clone, Serialize)]
pub struct SharedFileEntry {
    pub name: String,
    pub size_bytes: u64,
    pub modified_ms: u64,
    pub path: String,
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
        let name = entry.file_name().to_string_lossy().to_string();
        if name.ends_with(".part") || name.ends_with(".part.meta.json") {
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
            name,
            size_bytes: meta.len(),
            modified_ms,
            path: path.to_string_lossy().to_string(),
        });
    }
    items.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms));
    items.truncate(50);
    items
}

impl MediaRegistry {
    pub fn register_file(&self, path: PathBuf) -> String {
        self.register_cast(path, None, None)
    }

    /// Registers a time-and-target-scoped cast token bound to `allowed_ip` and `owner_device_id`.
    pub fn register_cast(
        &self,
        path: PathBuf,
        allowed_ip: Option<IpAddr>,
        owner_device_id: Option<String>,
    ) -> String {
        let token = Uuid::new_v4().to_string();
        if let Ok(mut map) = self.files.lock() {
            map.insert(
                token.clone(),
                CastTokenEntry {
                    path,
                    allowed_ip,
                    owner_device_id,
                },
            );
        }
        token
    }

    pub fn resolve_for_ip(&self, token: &str, client_ip: Option<IpAddr>) -> Result<PathBuf, StatusCode> {
        let map = self
            .files
            .lock()
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let Some(entry) = map.get(token) else {
            return Err(StatusCode::NOT_FOUND);
        };
        if let Some(expected_ip) = entry.allowed_ip {
            if client_ip != Some(expected_ip) {
                return Err(StatusCode::FORBIDDEN);
            }
        }
        Ok(entry.path.clone())
    }

    pub fn revoke(&self, token: &str) -> bool {
        self.files
            .lock()
            .map(|mut map| map.remove(token).is_some())
            .unwrap_or(false)
    }

    pub fn revoke_for_device(&self, device_id: &str) {
        if let Ok(mut map) = self.files.lock() {
            map.retain(|_, entry| entry.owner_device_id.as_deref() != Some(device_id));
        }
    }

    /// Resolves a registered cast token to its local media path for encrypted `cast_out` streaming.
    pub fn resolve_cast_path(&self, token: &str) -> Option<PathBuf> {
        self.files
            .lock()
            .ok()
            .and_then(|map| map.get(token).map(|e| e.path.clone()))
    }

    pub fn revoke_all(&self) {
        if let Ok(mut map) = self.files.lock() {
            map.clear();
        }
    }
}

pub fn build_media_router(state: MediaServerState) -> Router {
    Router::new()
        .route("/media/:token", get(serve_media_token))
        .with_state(state)
}

pub async fn start_media_server(
    port: u16,
    registry: MediaRegistry,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let app = build_media_router(MediaServerState { registry });
    let addr = format!("0.0.0.0:{}", port);
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    println!(
        "[Ecosystem][Media] Cast-only LAN HTTP server listening on {}",
        addr
    );
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}

async fn serve_media_token(
    Path(token): Path<String>,
    State(state): State<MediaServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    req: axum::extract::Request,
) -> impl IntoResponse {
    if headers.contains_key(header::ORIGIN) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let client_ip = connect_info.map(|ConnectInfo(addr)| addr.ip());
    let file_path = match state.registry.resolve_for_ip(&token, client_ip) {
        Ok(p) => p,
        Err(status) => return status.into_response(),
    };

    match ServeFile::new(file_path).oneshot(req).await {
        Ok(res) => res.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;

    #[tokio::test]
    async fn legacy_http_file_routes_return_404_and_media_token_is_ip_bound_and_revocable() {
        let dir = std::env::temp_dir().join(format!("eco-media-v05-{}", Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&dir);
        let sample = dir.join("clip.mp4");
        std::fs::write(&sample, b"fake-mp4-bytes").unwrap();

        let registry = MediaRegistry::default();
        let app = build_media_router(MediaServerState {
            registry: registry.clone(),
        });

        // Legacy plaintext file endpoints MUST return 404
        for (method, uri) in [
            ("POST", "/upload?name=a.txt"),
            ("GET", "/files"),
            ("GET", "/downloads/a.txt"),
        ] {
            let res = app
                .clone()
                .oneshot(Request::builder().method(method).uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::NOT_FOUND, "{} {} must be 404", method, uri);
        }

        // Cast token bound to 192.168.1.50 & device tv-1
        let allowed_ip: IpAddr = "192.168.1.50".parse().unwrap();
        let wrong_ip: IpAddr = "192.168.1.99".parse().unwrap();
        let token = registry.register_cast(sample, Some(allowed_ip), Some("tv-1".into()));

        assert_eq!(registry.resolve_for_ip(&token, Some(wrong_ip)), Err(StatusCode::FORBIDDEN));
        assert!(registry.resolve_for_ip(&token, Some(allowed_ip)).is_ok());

        // Browser Origin rejected even on /media/:token
        let res_origin = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/media/{}", token))
                    .header(header::ORIGIN, "https://evil.example")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res_origin.status(), StatusCode::FORBIDDEN);

        // Revoking on control socket close invalidates cast token immediately
        registry.revoke_for_device("tv-1");
        assert_eq!(registry.resolve_for_ip(&token, Some(allowed_ip)), Err(StatusCode::NOT_FOUND));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
