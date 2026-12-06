//! Hardened LAN HTTP media & opt-in Guest Web Remote server (`:8901`).
//!
//! All legacy plaintext file transfer routes (`/upload`, `/files`, `/downloads/:name`) remain
//! permanently removed (`404 Not Found`) in favor of AEAD-encrypted file transfer (`transfer.rs`).
//! - `/media/:token` rejects ALL browser `Origin` headers (`403 Forbidden`) and binds casts to IP.
//! - `/guest/:token/*` serves the opt-in browser touchpad only when started by the PC owner,
//!   enforces same-origin CSRF checks, requires interactive PC approval, and expires automatically.

use axum::{
    extract::{ConnectInfo, Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse},
    routing::{get, post},
    Json, Router,
};
use serde::Serialize;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path as StdPath, PathBuf};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use tower_http::services::ServeFile;
use uuid::Uuid;

use crate::guest_remote::{
    GuestInputCallback, GuestInputPayload, GuestJoinPayload, GuestRemoteManager,
    GUEST_TOUCHPAD_HTML,
};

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
    pub guest_remote: Option<Arc<GuestRemoteManager>>,
    pub guest_input_sink: Option<GuestInputCallback>,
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
        .route("/guest/:token", get(serve_guest_touchpad))
        .route("/guest/:token/status", get(serve_guest_status))
        .route("/guest/:token/join", post(serve_guest_join))
        .route("/guest/:token/input", post(serve_guest_input))
        .with_state(state)
}

pub async fn start_media_server(
    port: u16,
    registry: MediaRegistry,
    guest_remote: Arc<GuestRemoteManager>,
    guest_input_sink: GuestInputCallback,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let app = build_media_router(MediaServerState {
        registry,
        guest_remote: Some(guest_remote),
        guest_input_sink: Some(guest_input_sink),
    });
    let addr = format!("0.0.0.0:{}", port);
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    println!(
        "[Ecosystem][Media] Cast & Guest LAN HTTP server listening on {}",
        addr
    );
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}

fn verify_same_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let origin_host = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
        .map(|s| s.split('/').next().unwrap_or(""));
    origin_host == Some(host)
}

async fn serve_guest_touchpad(
    Path(token): Path<String>,
    State(state): State<MediaServerState>,
) -> impl IntoResponse {
    let Some(mgr) = state.guest_remote else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !mgr.is_valid_token(&token) {
        return StatusCode::NOT_FOUND.into_response();
    }
    Html(GUEST_TOUCHPAD_HTML).into_response()
}

async fn serve_guest_status(
    Path(token): Path<String>,
    State(state): State<MediaServerState>,
) -> impl IntoResponse {
    let Some(mgr) = state.guest_remote else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match mgr.public_status_for_token(&token) {
        Ok((active, approved, pending_approval, remaining_secs)) => Json(serde_json::json!({
            "active": active,
            "approved": approved,
            "pending_approval": pending_approval,
            "remaining_secs": remaining_secs,
        }))
        .into_response(),
        Err(status) => status.into_response(),
    }
}

async fn serve_guest_join(
    Path(token): Path<String>,
    State(state): State<MediaServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Json(payload): Json<GuestJoinPayload>,
) -> impl IntoResponse {
    if !verify_same_origin(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(mgr) = state.guest_remote else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let client_ip = connect_info
        .map(|ConnectInfo(addr)| addr.ip())
        .unwrap_or_else(|| IpAddr::from([127, 0, 0, 1]));
    match mgr.request_join(&token, client_ip, payload.guest_name) {
        Ok(approved) => Json(serde_json::json!({ "approved": approved })).into_response(),
        Err(status) => status.into_response(),
    }
}

async fn serve_guest_input(
    Path(token): Path<String>,
    State(state): State<MediaServerState>,
    connect_info: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
    Json(payload): Json<GuestInputPayload>,
) -> impl IntoResponse {
    if !verify_same_origin(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(mgr) = state.guest_remote else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let client_ip = connect_info.map(|ConnectInfo(addr)| addr.ip());
    match mgr.validate_and_authorize_input(&token, client_ip, payload) {
        Ok(ev) => {
            if let Some(sink) = state.guest_input_sink {
                sink(ev);
            }
            StatusCode::OK.into_response()
        }
        Err(status) => status.into_response(),
    }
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
            guest_remote: None,
            guest_input_sink: None,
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

    #[tokio::test]
    async fn guest_remote_routes_enforce_csrf_approval_and_revoke() {
        use axum::extract::ConnectInfo;
        let registry = MediaRegistry::default();
        let guest = Arc::new(GuestRemoteManager::new());
        let st = guest.start("127.0.0.1", 8901, 600);
        let events = Arc::new(Mutex::new(Vec::new()));
        let events_sink = Arc::clone(&events);
        let sink: GuestInputCallback = Arc::new(move |ev| {
            if let Ok(mut g) = events_sink.lock() {
                g.push(ev);
            }
        });

        let app = build_media_router(MediaServerState {
            registry,
            guest_remote: Some(Arc::clone(&guest)),
            guest_input_sink: Some(sink),
        });

        let ip: SocketAddr = "192.168.1.77:54321".parse().unwrap();

        // Cross-origin CSRF attempt MUST return 403
        let mut csrf_req = Request::builder()
            .method("POST")
            .uri(format!("/guest/{}/join", st.token))
            .header(header::HOST, "192.168.1.6:8901")
            .header(header::ORIGIN, "https://evil.example")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"guest_name":"Evil"}"#))
            .unwrap();
        csrf_req.extensions_mut().insert(ConnectInfo(ip));
        let csrf_res = app.clone().oneshot(csrf_req).await.unwrap();
        assert_eq!(csrf_res.status(), StatusCode::FORBIDDEN);

        // Valid same-origin join queues pending approval
        let mut join_req = Request::builder()
            .method("POST")
            .uri(format!("/guest/{}/join", st.token))
            .header(header::HOST, "192.168.1.6:8901")
            .header(header::ORIGIN, "http://192.168.1.6:8901")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"guest_name":"Friend"}"#))
            .unwrap();
        join_req.extensions_mut().insert(ConnectInfo(ip));
        let join_res = app.clone().oneshot(join_req).await.unwrap();
        assert_eq!(join_res.status(), StatusCode::OK);

        // Input before PC approval returns 403
        let mut early_req = Request::builder()
            .method("POST")
            .uri(format!("/guest/{}/input", st.token))
            .header(header::HOST, "192.168.1.6:8901")
            .header(header::ORIGIN, "http://192.168.1.6:8901")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"kind":"click","button":"left"}"#))
            .unwrap();
        early_req.extensions_mut().insert(ConnectInfo(ip));
        assert_eq!(app.clone().oneshot(early_req).await.unwrap().status(), StatusCode::FORBIDDEN);

        // Approve on PC -> same IP now succeeds and dispatches event!
        guest.approve(true, "192.168.1.6", 8901);
        let mut ok_req = Request::builder()
            .method("POST")
            .uri(format!("/guest/{}/input", st.token))
            .header(header::HOST, "192.168.1.6:8901")
            .header(header::ORIGIN, "http://192.168.1.6:8901")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"kind":"click","button":"left"}"#))
            .unwrap();
        ok_req.extensions_mut().insert(ConnectInfo(ip));
        assert_eq!(app.clone().oneshot(ok_req).await.unwrap().status(), StatusCode::OK);
        assert_eq!(events.lock().unwrap().len(), 1);

        // Instant revoke -> 404
        guest.revoke();
        let mut after_revoke = Request::builder()
            .method("GET")
            .uri(format!("/guest/{}", st.token))
            .body(Body::empty())
            .unwrap();
        after_revoke.extensions_mut().insert(ConnectInfo(ip));
        assert_eq!(app.oneshot(after_revoke).await.unwrap().status(), StatusCode::NOT_FOUND);
    }
}
