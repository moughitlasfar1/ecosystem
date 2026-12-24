use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use keyring::Entry;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::db::GalleryDb;
use crate::thumbnails::mime_for_path;

pub const GOOGLE_PHOTOS_SCOPE: &str = "https://www.googleapis.com/auth/photoslibrary.appendonly";
pub const MAX_BATCH_CREATE: usize = 50;
const KEYRING_SERVICE: &str = "ecosystem-gallery";
const KEYRING_ACCOUNT: &str = "google_photos_refresh_token";

#[derive(Debug, Clone, Serialize)]
pub struct UploadStatus {
    pub signed_in: bool,
    pub active: bool,
    pub paused: bool,
    pub queue_count: usize,
    pub uploaded_count: u64,
    pub last_synced_at: Option<i64>,
    pub last_error: Option<String>,
}

struct UploaderState {
    paused: bool,
    active: bool,
    queue: VecDeque<PathBuf>,
    last_error: Option<String>,
    access_token: Option<(String, Instant)>,
    client_id: String,
    client_secret: String,
}

pub struct GooglePhotosManager {
    db: Arc<GalleryDb>,
    state: Mutex<UploaderState>,
    http: reqwest::Client,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: Option<u64>,
    refresh_token: Option<String>,
}

pub fn sha256_file_hex(path: &Path) -> Result<String, String> {
    let mut f = fs::File::open(path).map_err(|e| format!("Open failed: {}", e))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("Read failed: {}", e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub fn load_refresh_token() -> Option<String> {
    Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
        .ok()?
        .get_password()
        .ok()
        .filter(|s| !s.trim().is_empty())
}

pub fn store_refresh_token(token: &str) -> Result<(), String> {
    Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
        .map_err(|e| format!("Keyring init failed: {}", e))?
        .set_password(token)
        .map_err(|e| format!("Keyring store failed: {}", e))
}

pub fn clear_refresh_token() -> Result<(), String> {
    let entry = Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
        .map_err(|e| format!("Keyring init failed: {}", e))?;
    let _ = entry.delete_credential();
    Ok(())
}

/// Chunks upload tokens into serial `mediaItems:batchCreate` batches (<= 50 items per Google API spec).
pub fn chunk_batch_items<T: Clone>(items: &[T]) -> Vec<Vec<T>> {
    items.chunks(MAX_BATCH_CREATE).map(|c| c.to_vec()).collect()
}

pub fn generate_pkce_pair() -> (String, String) {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    let verifier = URL_SAFE_NO_PAD.encode(bytes);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    (verifier, challenge)
}

impl GooglePhotosManager {
    pub fn new(db: Arc<GalleryDb>, client_id: String, client_secret: String, paused: bool) -> Self {
        Self {
            db,
            state: Mutex::new(UploaderState {
                paused,
                active: false,
                queue: VecDeque::new(),
                last_error: None,
                access_token: None,
                client_id,
                client_secret,
            }),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(60))
                .build()
                .unwrap_or_default(),
        }
    }

    pub fn update_credentials(&self, client_id: String, client_secret: String) {
        if let Ok(mut s) = self.state.lock() {
            s.client_id = client_id;
            s.client_secret = client_secret;
        }
    }

    pub fn set_paused(&self, paused: bool) {
        if let Ok(mut s) = self.state.lock() {
            s.paused = paused;
        }
    }

    pub fn enqueue_path(&self, path: PathBuf) {
        if !path.is_file() {
            return;
        }
        if let Ok(mut s) = self.state.lock() {
            if !s.queue.iter().any(|p| p == &path) {
                s.queue.push_back(path);
            }
        }
    }

    pub fn status(&self) -> UploadStatus {
        let (uploaded_count, last_synced_at) = self.db.count_uploads();
        let signed_in = load_refresh_token().is_some();
        let Ok(s) = self.state.lock() else {
            return UploadStatus {
                signed_in,
                active: false,
                paused: true,
                queue_count: 0,
                uploaded_count,
                last_synced_at,
                last_error: None,
            };
        };
        UploadStatus {
            signed_in,
            active: s.active,
            paused: s.paused,
            queue_count: s.queue.len(),
            uploaded_count,
            last_synced_at,
            last_error: s.last_error.clone(),
        }
    }

    /// Runs desktop OAuth 2.0 loopback PKCE flow (`photoslibrary.appendonly`), opening the system
    /// browser and persisting the resulting refresh token strictly inside KWallet / Secret Service.
    pub async fn start_oauth_loopback(&self) -> Result<String, String> {
        let (client_id, client_secret) = {
            let s = self.state.lock().map_err(|_| "Lock poisoned".to_string())?;
            if s.client_id.trim().is_empty() {
                return Err("Set your Google OAuth Desktop Client ID in Settings first.".to_string());
            }
            (s.client_id.trim().to_string(), s.client_secret.trim().to_string())
        };

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| format!("Loopback bind failed: {}", e))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let redirect_uri = format!("http://127.0.0.1:{}/oauth2callback", port);
        let (verifier, challenge) = generate_pkce_pair();

        let auth_url = format!(
            "https://accounts.google.com/o/oauth2/v2/auth?response_type=code&client_id={}&redirect_uri={}&scope={}&access_type=offline&prompt=consent&code_challenge={}&code_challenge_method=S256",
            url::form_urlencoded::byte_serialize(client_id.as_bytes()).collect::<String>(),
            url::form_urlencoded::byte_serialize(redirect_uri.as_bytes()).collect::<String>(),
            url::form_urlencoded::byte_serialize(GOOGLE_PHOTOS_SCOPE.as_bytes()).collect::<String>(),
            challenge
        );

        let _ = std::process::Command::new("xdg-open").arg(&auth_url).spawn();

        let accept = tokio::time::timeout(Duration::from_secs(180), listener.accept())
            .await
            .map_err(|_| "OAuth sign-in timed out after 3 minutes.".to_string())?
            .map_err(|e| format!("OAuth callback accept failed: {}", e))?;

        let (mut stream, _) = accept;
        let mut buf = [0u8; 4096];
        let n = stream.read(&mut buf).await.map_err(|e| e.to_string())?;
        let req = String::from_utf8_lossy(&buf[..n]);
        let code = req
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|path| url::Url::parse(&format!("http://127.0.0.1{}", path)).ok())
            .and_then(|u| u.query_pairs().find(|(k, _)| k == "code").map(|(_, v)| v.to_string()));

        let body = if code.is_some() {
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<h2>Ecosystem Gallery connected to Google Photos.</h2><p>You can close this tab.</p>"
        } else {
            "HTTP/1.1 400 Bad Request\r\nContent-Type: text/html\r\n\r\n<h2>Authorization cancelled or missing code.</h2>"
        };
        let _ = stream.write_all(body.as_bytes()).await;
        let _ = stream.flush().await;

        let auth_code = code.ok_or_else(|| "OAuth authorization code not received.".to_string())?;
        let mut form = vec![
            ("code", auth_code),
            ("client_id", client_id),
            ("redirect_uri", redirect_uri),
            ("grant_type", "authorization_code".to_string()),
            ("code_verifier", verifier),
        ];
        if !client_secret.is_empty() {
            form.push(("client_secret", client_secret));
        }

        let resp: TokenResponse = self
            .http
            .post("https://oauth2.googleapis.com/token")
            .form(&form)
            .send()
            .await
            .map_err(|e| format!("Token exchange failed: {}", e))?
            .error_for_status()
            .map_err(|e| format!("Token exchange error: {}", e))?
            .json()
            .await
            .map_err(|e| format!("Token parse error: {}", e))?;

        if let Some(ref rt) = resp.refresh_token {
            store_refresh_token(rt)?;
        }
        let ttl = resp.expires_in.unwrap_or(3500).saturating_sub(60);
        if let Ok(mut s) = self.state.lock() {
            s.access_token = Some((resp.access_token, Instant::now() + Duration::from_secs(ttl)));
            s.last_error = None;
        }
        Ok("Connected to Google Photos (token stored in OS keyring).".to_string())
    }

    async fn get_access_token(&self) -> Result<String, String> {
        let (cached, client_id, client_secret) = {
            let s = self.state.lock().map_err(|_| "Lock poisoned".to_string())?;
            let valid = s
                .access_token
                .as_ref()
                .filter(|(_, exp)| Instant::now() < *exp)
                .map(|(tok, _)| tok.clone());
            (valid, s.client_id.clone(), s.client_secret.clone())
        };
        if let Some(tok) = cached {
            return Ok(tok);
        }
        let refresh = load_refresh_token()
            .ok_or_else(|| "Google Photos not signed in (no keyring refresh token).".to_string())?;
        let mut form = vec![
            ("refresh_token", refresh),
            ("client_id", client_id),
            ("grant_type", "refresh_token".to_string()),
        ];
        if !client_secret.is_empty() {
            form.push(("client_secret", client_secret));
        }
        let resp: TokenResponse = self
            .http
            .post("https://oauth2.googleapis.com/token")
            .form(&form)
            .send()
            .await
            .map_err(|e| format!("Refresh token request failed: {}", e))?
            .error_for_status()
            .map_err(|e| format!("Refresh token HTTP error: {}", e))?
            .json()
            .await
            .map_err(|e| format!("Refresh token parse failed: {}", e))?;

        let ttl = resp.expires_in.unwrap_or(3500).saturating_sub(60);
        let token = resp.access_token.clone();
        if let Ok(mut s) = self.state.lock() {
            s.access_token = Some((resp.access_token, Instant::now() + Duration::from_secs(ttl)));
        }
        Ok(token)
    }

    async fn upload_bytes(&self, access_token: &str, path: &Path) -> Result<String, String> {
        let bytes = fs::read(path).map_err(|e| format!("Read file failed: {}", e))?;
        let mime = mime_for_path(path);
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("photo.bin")
            .to_string();

        let mut backoff = Duration::from_secs(2);
        for attempt in 0..4 {
            let res = self
                .http
                .post("https://photoslibrary.googleapis.com/v1/uploads")
                .bearer_auth(access_token)
                .header("Content-Type", "application/octet-stream")
                .header("X-Goog-Upload-Content-Type", mime)
                .header("X-Goog-Upload-Protocol", "raw")
                .header("X-Goog-Upload-File-Name", &name)
                .body(bytes.clone())
                .send()
                .await;
            match res {
                Ok(r) if r.status().is_success() => {
                    return r
                        .text()
                        .await
                        .map_err(|e| format!("Read upload token failed: {}", e));
                }
                Ok(r) if r.status().as_u16() == 429 || r.status().is_server_error() => {
                    if attempt == 3 {
                        return Err(format!("Google Photos upload HTTP {}", r.status()));
                    }
                    tokio::time::sleep(backoff).await;
                    backoff *= 2;
                }
                Ok(r) => return Err(format!("Google Photos upload HTTP {}", r.status())),
                Err(e) => {
                    if attempt == 3 {
                        return Err(format!("Upload network error: {}", e));
                    }
                    tokio::time::sleep(backoff).await;
                    backoff *= 2;
                }
            }
        }
        Err("Upload retries exhausted".to_string())
    }

    async fn batch_create_serial(
        &self,
        access_token: &str,
        uploaded: &[(PathBuf, String, String)], // (path, sha256, upload_token)
    ) -> Result<(), String> {
        for chunk in chunk_batch_items(uploaded) {
            let new_items: Vec<serde_json::Value> = chunk
                .iter()
                .map(|(path, _, tok)| {
                    let name = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("photo");
                    serde_json::json!({
                        "description": name,
                        "simpleMediaItem": {
                            "fileName": name,
                            "uploadToken": tok
                        }
                    })
                })
                .collect();

            let resp: serde_json::Value = self
                .http
                .post("https://photoslibrary.googleapis.com/v1/mediaItems:batchCreate")
                .bearer_auth(access_token)
                .json(&serde_json::json!({ "newMediaItems": new_items }))
                .send()
                .await
                .map_err(|e| format!("batchCreate failed: {}", e))?
                .error_for_status()
                .map_err(|e| format!("batchCreate HTTP error: {}", e))?
                .json()
                .await
                .map_err(|e| format!("batchCreate parse failed: {}", e))?;

            let results = resp
                .get("newMediaItemResults")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();

            for (idx, (path, sha, _)) in chunk.iter().enumerate() {
                let media_id = results
                    .get(idx)
                    .and_then(|r| r.get("mediaItem"))
                    .and_then(|m| m.get("id"))
                    .and_then(|id| id.as_str());
                let _ = self
                    .db
                    .record_upload(sha, &path.to_string_lossy(), media_id);
            }
        }
        Ok(())
    }

    pub fn spawn_background_worker(self: &Arc<Self>) {
        let mgr = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(3)).await;
                let batch_paths: Vec<PathBuf> = {
                    let Ok(mut s) = mgr.state.lock() else {
                        continue;
                    };
                    if s.paused || s.queue.is_empty() || load_refresh_token().is_none() {
                        s.active = false;
                        continue;
                    }
                    s.active = true;
                    let mut out = Vec::new();
                    while out.len() < MAX_BATCH_CREATE {
                        if let Some(p) = s.queue.pop_front() {
                            out.push(p);
                        } else {
                            break;
                        }
                    }
                    out
                };

                if batch_paths.is_empty() {
                    continue;
                }

                let token = match mgr.get_access_token().await {
                    Ok(t) => t,
                    Err(err) => {
                        if let Ok(mut s) = mgr.state.lock() {
                            for p in batch_paths.into_iter().rev() {
                                s.queue.push_front(p);
                            }
                            s.last_error = Some(err);
                            s.active = false;
                        }
                        continue;
                    }
                };

                let mut uploaded = Vec::new();
                for path in batch_paths {
                    let Ok(sha) = sha256_file_hex(&path) else {
                        continue;
                    };
                    if mgr.db.is_uploaded_sha256(&sha) {
                        continue;
                    }
                    match mgr.upload_bytes(&token, &path).await {
                        Ok(up_tok) => uploaded.push((path, sha, up_tok)),
                        Err(err) => {
                            if let Ok(mut s) = mgr.state.lock() {
                                s.last_error = Some(err);
                                s.queue.push_back(path);
                            }
                        }
                    }
                }

                if !uploaded.is_empty() {
                    if let Err(err) = mgr.batch_create_serial(&token, &uploaded).await {
                        if let Ok(mut s) = mgr.state.lock() {
                            s.last_error = Some(err);
                        }
                    } else if let Ok(mut s) = mgr.state.lock() {
                        s.last_error = None;
                    }
                }
                if let Ok(mut s) = mgr.state.lock() {
                    s.active = false;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_batch_create_at_fifty_items() {
        let items: Vec<u32> = (0..120).collect();
        let chunks = chunk_batch_items(&items);
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0].len(), 50);
        assert_eq!(chunks[1].len(), 50);
        assert_eq!(chunks[2].len(), 20);
    }

    #[test]
    fn pkce_pair_is_url_safe_and_non_empty() {
        let (verifier, challenge) = generate_pkce_pair();
        assert!(verifier.len() >= 43);
        assert!(challenge.len() >= 43);
        assert!(!verifier.contains('='));
        assert!(!challenge.contains('='));
    }
}
