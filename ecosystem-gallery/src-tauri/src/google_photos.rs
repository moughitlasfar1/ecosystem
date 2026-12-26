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

pub fn parse_oauth_error_body(status: reqwest::StatusCode, body: &str) -> String {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(body) {
        let err = val.get("error").and_then(|v| v.as_str()).unwrap_or("");
        let desc = val
            .get("error_description")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let mut msg = if !err.is_empty() && !desc.is_empty() {
            format!("Google OAuth token error ({}): {} — {}", status.as_u16(), err, desc)
        } else if !desc.is_empty() {
            format!("Google OAuth token error ({}): {}", status.as_u16(), desc)
        } else if !err.is_empty() {
            format!("Google OAuth token error ({}): {}", status.as_u16(), err)
        } else {
            format!("Google OAuth token error HTTP {}", status.as_u16())
        };
        if desc.to_ascii_lowercase().contains("client_secret")
            || body.to_ascii_lowercase().contains("client_secret")
        {
            msg.push_str(" Paste your Google OAuth Desktop Client Secret in Settings → Ecosystem & Sync.");
        }
        return msg;
    }
    let trimmed = body.trim();
    if trimmed.is_empty() {
        format!("Google OAuth token exchange failed (HTTP {}).", status.as_u16())
    } else {
        format!("Google OAuth token error ({}): {}", status.as_u16(), trimmed)
    }
}

pub fn parse_callback_query(
    request_line: &str,
) -> Option<(String, Option<String>, Option<String>, Option<String>)> {
    let target = request_line.split_whitespace().nth(1)?;
    let url = url::Url::parse(&format!("http://127.0.0.1{}", target)).ok()?;
    let path = url.path().to_string();
    let mut code = None;
    let mut error = None;
    let mut error_description = None;
    for (k, v) in url.query_pairs() {
        match k.as_ref() {
            "code" => code = Some(v.to_string()),
            "error" => error = Some(v.to_string()),
            "error_description" => error_description = Some(v.to_string()),
            _ => {}
        }
    }
    Some((path, code, error, error_description))
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

async fn write_html_response(stream: &mut tokio::net::TcpStream, status_line: &str, html: &str) {
    let resp = format!(
        "HTTP/1.1 {}\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
        status_line,
        html.len(),
        html
    );
    let _ = stream.write_all(resp.as_bytes()).await;
    let _ = stream.flush().await;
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

    pub fn record_error(&self, msg: &str) {
        if let Ok(mut s) = self.state.lock() {
            s.last_error = Some(msg.to_string());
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
                let msg = "Set your Google OAuth Desktop Client ID in Settings first.".to_string();
                drop(s);
                self.record_error(&msg);
                return Err(msg);
            }
            (s.client_id.trim().to_string(), s.client_secret.trim().to_string())
        };

        let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| {
            let msg = format!("Loopback bind failed: {}", e);
            self.record_error(&msg);
            msg
        })?;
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

        if let Err(e) = std::process::Command::new("xdg-open").arg(&auth_url).spawn() {
            let msg = format!("Could not open browser with xdg-open: {}", e);
            self.record_error(&msg);
            return Err(msg);
        }

        let deadline = Instant::now() + Duration::from_secs(180);
        let (mut stream, code, oauth_err, oauth_err_desc) = loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                let msg = "OAuth sign-in timed out after 3 minutes.".to_string();
                self.record_error(&msg);
                return Err(msg);
            }
            let accept = tokio::time::timeout(remaining, listener.accept())
                .await
                .map_err(|_| {
                    let msg = "OAuth sign-in timed out after 3 minutes.".to_string();
                    self.record_error(&msg);
                    msg
                })?
                .map_err(|e| {
                    let msg = format!("OAuth callback accept failed: {}", e);
                    self.record_error(&msg);
                    msg
                })?;

            let (mut s, _) = accept;
            let mut buf = [0u8; 4096];
            let n = match tokio::time::timeout(Duration::from_secs(5), s.read(&mut buf)).await {
                Ok(Ok(n)) => n,
                _ => continue,
            };
            if n == 0 {
                // Speculative TCP preconnect from browser; wait for real callback.
                continue;
            }
            let req = String::from_utf8_lossy(&buf[..n]);
            let Some(req_line) = req.lines().next() else {
                continue;
            };
            let Some((path, code, err, err_desc)) = parse_callback_query(req_line) else {
                continue;
            };
            if path != "/oauth2callback" {
                let _ = s
                    .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                    .await;
                let _ = s.flush().await;
                continue;
            }
            break (s, code, err, err_desc);
        };

        if let Some(err) = oauth_err {
            let detail = oauth_err_desc.unwrap_or_default();
            let msg = if detail.is_empty() {
                format!("Google OAuth denied: {}", err)
            } else {
                format!("Google OAuth denied ({}): {}", err, detail)
            };
            write_html_response(
                &mut stream,
                "400 Bad Request",
                &format!(
                    "<!doctype html><html><body style='font-family:system-ui;padding:32px;'><h2>Google Photos sign-in failed</h2><p>{}</p><p>You can close this tab and return to Ecosystem Gallery.</p></body></html>",
                    escape_html(&msg)
                ),
            )
            .await;
            self.record_error(&msg);
            return Err(msg);
        }

        let Some(auth_code) = code else {
            let msg = "OAuth authorization code was missing from callback.".to_string();
            write_html_response(
                &mut stream,
                "400 Bad Request",
                &format!(
                    "<!doctype html><html><body style='font-family:system-ui;padding:32px;'><h2>Authorization cancelled</h2><p>{}</p></body></html>",
                    escape_html(&msg)
                ),
            )
            .await;
            self.record_error(&msg);
            return Err(msg);
        };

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

        let http_resp = match self
            .http
            .post("https://oauth2.googleapis.com/token")
            .form(&form)
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                let msg = format!("Token exchange network error: {}", e);
                write_html_response(
                    &mut stream,
                    "502 Bad Gateway",
                    &format!(
                        "<!doctype html><html><body style='font-family:system-ui;padding:32px;'><h2>Token exchange failed</h2><p>{}</p></body></html>",
                        escape_html(&msg)
                    ),
                )
                .await;
                self.record_error(&msg);
                return Err(msg);
            }
        };

        let status = http_resp.status();
        let raw_body = http_resp.text().await.unwrap_or_default();
        if !status.is_success() {
            let msg = parse_oauth_error_body(status, &raw_body);
            write_html_response(
                &mut stream,
                "400 Bad Request",
                &format!(
                    "<!doctype html><html><body style='font-family:system-ui;padding:32px;'><h2>Google Photos sign-in failed</h2><p>{}</p><p>You can close this tab and update Settings → Ecosystem &amp; Sync.</p></body></html>",
                    escape_html(&msg)
                ),
            )
            .await;
            self.record_error(&msg);
            return Err(msg);
        }

        let resp: TokenResponse = match serde_json::from_str(&raw_body) {
            Ok(t) => t,
            Err(e) => {
                let msg = format!("Token parse error: {}", e);
                write_html_response(
                    &mut stream,
                    "500 Internal Server Error",
                    &format!(
                        "<!doctype html><html><body style='font-family:system-ui;padding:32px;'><h2>Token parse error</h2><p>{}</p></body></html>",
                        escape_html(&msg)
                    ),
                )
                .await;
                self.record_error(&msg);
                return Err(msg);
            }
        };

        if let Some(ref rt) = resp.refresh_token {
            if let Err(e) = store_refresh_token(rt) {
                let msg = format!("Could not store refresh token in OS keyring: {}", e);
                write_html_response(
                    &mut stream,
                    "500 Internal Server Error",
                    &format!(
                        "<!doctype html><html><body style='font-family:system-ui;padding:32px;'><h2>Keyring error</h2><p>{}</p></body></html>",
                        escape_html(&msg)
                    ),
                )
                .await;
                self.record_error(&msg);
                return Err(msg);
            }
            if load_refresh_token().is_none() {
                let msg = "OS keyring accepted the refresh token but reading it back returned empty. Check Secret Service / KWallet.".to_string();
                write_html_response(
                    &mut stream,
                    "500 Internal Server Error",
                    &format!(
                        "<!doctype html><html><body style='font-family:system-ui;padding:32px;'><h2>Keyring readback failed</h2><p>{}</p></body></html>",
                        escape_html(&msg)
                    ),
                )
                .await;
                self.record_error(&msg);
                return Err(msg);
            }
        } else if load_refresh_token().is_none() {
            let msg = "Google did not return a refresh token. Revoke Ecosystem Gallery at myaccount.google.com/permissions and sign in again.".to_string();
            write_html_response(
                &mut stream,
                "400 Bad Request",
                &format!(
                    "<!doctype html><html><body style='font-family:system-ui;padding:32px;'><h2>No refresh token received</h2><p>{}</p></body></html>",
                    escape_html(&msg)
                ),
            )
            .await;
            self.record_error(&msg);
            return Err(msg);
        }

        let ttl = resp.expires_in.unwrap_or(3500).saturating_sub(60);
        if let Ok(mut s) = self.state.lock() {
            s.access_token = Some((resp.access_token, Instant::now() + Duration::from_secs(ttl)));
            s.last_error = None;
        }
        write_html_response(
            &mut stream,
            "200 OK",
            "<!doctype html><html><body style='font-family:system-ui;padding:32px;'><h2>Ecosystem Gallery connected to Google Photos.</h2><p>You can close this tab now.</p></body></html>",
        )
        .await;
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

    #[test]
    fn parses_google_oauth_error_body_with_client_secret_hint() {
        let body = r#"{"error":"invalid_request","error_description":"client_secret is missing."}"#;
        let msg = parse_oauth_error_body(reqwest::StatusCode::BAD_REQUEST, body);
        assert!(msg.contains("400"));
        assert!(msg.contains("invalid_request"));
        assert!(msg.contains("client_secret is missing."));
        assert!(msg.contains("Client Secret"));
    }

    #[test]
    fn parses_oauth_callback_query_and_ignores_favicon() {
        let (path, code, err, _) =
            parse_callback_query("GET /oauth2callback?code=abc123&scope=foo HTTP/1.1").unwrap();
        assert_eq!(path, "/oauth2callback");
        assert_eq!(code.as_deref(), Some("abc123"));
        assert!(err.is_none());

        let (path2, code2, err2, desc2) =
            parse_callback_query("GET /oauth2callback?error=access_denied&error_description=Cancelled HTTP/1.1").unwrap();
        assert_eq!(path2, "/oauth2callback");
        assert!(code2.is_none());
        assert_eq!(err2.as_deref(), Some("access_denied"));
        assert_eq!(desc2.as_deref(), Some("Cancelled"));

        let (fav_path, _, _, _) = parse_callback_query("GET /favicon.ico HTTP/1.1").unwrap();
        assert_eq!(fav_path, "/favicon.ico");
    }
}
