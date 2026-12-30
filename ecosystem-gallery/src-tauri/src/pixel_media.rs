//! Authenticated remote media integration for Pixel phones via Ecosystem PC Hub IPC.
//!
//! Virtual URI scheme used inside `ecosystem-gallery`:
//!   `pixel://<hex_id>/<url_encoded_name>`
//!
//! Security:
//! - Only fetches from the authenticated LAN endpoint provided by `pc-client` over the
//!   local `0600` Unix IPC socket.
//! - Bearer tokens stay strictly in Rust memory — never sent to the WebView or written to disk.
//! - `id` is validated as strict hex (`is_safe_pixel_id`) and filenames are sanitized before
//!   touching the local cache or `~/Pictures/Ecosystem/Pixel`.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::ecosystem_ipc::fetch_pixel_media_endpoint;
use crate::scanner::MediaItem;

pub const PIXEL_URI_PREFIX: &str = "pixel://";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PixelEndpoint {
    pub online: bool,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub roots: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteMediaEntry {
    pub id: String,
    pub name: String,
    pub folder: String,
    pub rel_path: String,
    pub ext: String,
    pub kind: String,
    pub mime_type: String,
    pub size_bytes: u64,
    pub modified_at: i64,
}

#[derive(Debug, Clone, Deserialize)]
struct RemoteMediaListResponse {
    items: Vec<RemoteMediaEntry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PixelSyncResult {
    pub online: bool,
    pub items: Vec<MediaItem>,
    pub cached_count: usize,
    pub detail: String,
}

pub fn is_pixel_path(path: &str) -> bool {
    path.starts_with(PIXEL_URI_PREFIX)
}

pub fn is_safe_pixel_id(id: &str) -> bool {
    (8..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn sanitize_filename(raw: &str) -> String {
    let base = raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("pixel_media")
        .trim();
    let cleaned: String = base
        .chars()
        .filter(|c| !matches!(c, '\0' | '/' | '\\') && !c.is_control())
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "pixel_media".to_string()
    } else {
        cleaned
    }
}

pub fn make_pixel_path(id: &str, name: &str) -> String {
    let enc: String = url::form_urlencoded::byte_serialize(name.as_bytes()).collect();
    format!("{}{}/{}", PIXEL_URI_PREFIX, id, enc)
}

pub fn parse_pixel_path(path: &str) -> Option<(String, String)> {
    let rest = path.strip_prefix(PIXEL_URI_PREFIX)?;
    let (id, enc_name) = rest.split_once('/')?;
    if !is_safe_pixel_id(id) {
        return None;
    }
    let decoded = url::form_urlencoded::parse(format!("n={}", enc_name).as_bytes())
        .find(|(k, _)| k == "n")
        .map(|(_, v)| v.into_owned())
        .unwrap_or_else(|| enc_name.to_string());
    let name = sanitize_filename(&decoded);
    Some((id.to_string(), name))
}

fn entry_to_media_item(entry: RemoteMediaEntry) -> MediaItem {
    let lower_folder = entry.folder.to_ascii_lowercase();
    let lower_name = entry.name.to_ascii_lowercase();
    let ext = entry.ext.to_ascii_lowercase();
    let is_screenshot = lower_folder.contains("screenshot") || lower_name.contains("screenshot");
    let is_animated = ext == "gif";
    MediaItem {
        path: make_pixel_path(&entry.id, &entry.name),
        name: entry.name,
        folder: format!("Pixel/{}", entry.folder),
        ext,
        kind: if entry.kind == "video" {
            "video".to_string()
        } else {
            "image".to_string()
        },
        size_bytes: entry.size_bytes,
        width: 0,
        height: 0,
        duration_secs: None,
        video_codec: None,
        modified_at: entry.modified_at,
        is_favorite: false,
        is_phone_recent: true,
        is_screenshot,
        is_animated,
    }
}

fn mime_from_ext(ext: &str) -> String {
    match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mov" => "video/quicktime",
        _ => "application/octet-stream",
    }
    .to_string()
}

fn unique_dest_path(dir: &Path, filename: &str) -> PathBuf {
    let clean = sanitize_filename(filename);
    let candidate = dir.join(&clean);
    if !candidate.exists() {
        return candidate;
    }
    let p = Path::new(&clean);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("pixel");
    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
    for i in 1..1000 {
        let next_name = if ext.is_empty() {
            format!("{}_{}", stem, i)
        } else {
            format!("{}_{}.{}", stem, i, ext)
        };
        let next = dir.join(next_name);
        if !next.exists() {
            return next;
        }
    }
    dir.join(format!("{}_{}", stem, std::process::id()))
}

pub struct PixelMediaManager {
    cache_dir: PathBuf,
    endpoint: Mutex<Option<PixelEndpoint>>,
    http: reqwest::Client,
}

impl PixelMediaManager {
    pub fn new(thumb_cache_base: &Path) -> Self {
        let cache_dir = thumb_cache_base.join("pixel");
        let _ = std::fs::create_dir_all(cache_dir.join("thumbs"));
        let _ = std::fs::create_dir_all(cache_dir.join("files"));
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(12))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            cache_dir,
            endpoint: Mutex::new(None),
            http,
        }
    }

    pub fn set_endpoint_for_test(&self, ep: Option<PixelEndpoint>) {
        if let Ok(mut g) = self.endpoint.lock() {
            *g = ep;
        }
    }

    pub fn stream_endpoint(&self) -> Option<(String, u16, String)> {
        let g = self.endpoint.lock().ok()?;
        let ep = g.as_ref()?;
        if !ep.online {
            return None;
        }
        Some((
            ep.host.clone()?,
            ep.port?,
            ep.token.clone()?,
        ))
    }

    fn index_path(&self) -> PathBuf {
        self.cache_dir.join("index.json")
    }

    fn thumb_path(&self, id: &str, ext: &str) -> PathBuf {
        self.cache_dir.join("thumbs").join(format!("{}.{}", id, ext))
    }

    fn find_cached_thumb(&self, id: &str) -> Option<(Vec<u8>, String)> {
        for (ext, mime) in [
            ("jpg", "image/jpeg"),
            ("png", "image/png"),
            ("svg", "image/svg+xml"),
            ("webp", "image/webp"),
        ] {
            let p = self.thumb_path(id, ext);
            if p.is_file() {
                if let Ok(bytes) = std::fs::read(&p) {
                    if !bytes.is_empty() {
                        return Some((bytes, mime.to_string()));
                    }
                }
            }
        }
        None
    }

    pub fn cached_file_path(&self, id: &str, name: &str) -> Option<PathBuf> {
        if !is_safe_pixel_id(id) {
            return None;
        }
        let p = self
            .cache_dir
            .join("files")
            .join(format!("{}_{}", id, sanitize_filename(name)));
        if p.is_file() {
            Some(p)
        } else {
            None
        }
    }

    fn count_cached_thumbs(&self) -> usize {
        std::fs::read_dir(self.cache_dir.join("thumbs"))
            .map(|rd| rd.flatten().filter(|e| e.path().is_file()).count())
            .unwrap_or(0)
    }

    fn load_cached_items(&self) -> Vec<MediaItem> {
        let Ok(raw) = std::fs::read_to_string(self.index_path()) else {
            return Vec::new();
        };
        let Ok(entries) = serde_json::from_str::<Vec<RemoteMediaEntry>>(&raw) else {
            return Vec::new();
        };
        entries.into_iter().map(entry_to_media_item).collect()
    }

    fn save_cached_entries(&self, entries: &[RemoteMediaEntry]) {
        let _ = std::fs::create_dir_all(&self.cache_dir);
        let tmp = self.cache_dir.join("index.json.tmp");
        if let Ok(json) = serde_json::to_string(entries) {
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, self.index_path());
            }
        }
    }

    async fn resolve_endpoint(&self, refresh_ipc: bool) -> Option<(String, u16, String)> {
        if refresh_ipc {
            let fetched = tokio::task::spawn_blocking(fetch_pixel_media_endpoint)
                .await
                .ok()
                .flatten();
            if let Some(ep) = fetched {
                if ep.online {
                    if let Ok(mut g) = self.endpoint.lock() {
                        *g = Some(ep);
                    }
                } else if let Ok(mut g) = self.endpoint.lock() {
                    *g = None;
                }
            }
        }
        self.stream_endpoint()
    }

    pub async fn sync_library(&self) -> PixelSyncResult {
        self.sync_library_inner(true).await
    }

    pub async fn sync_library_using_current_endpoint(&self) -> PixelSyncResult {
        self.sync_library_inner(false).await
    }

    async fn sync_library_inner(&self, refresh_ipc: bool) -> PixelSyncResult {
        if let Some((host, port, token)) = self.resolve_endpoint(refresh_ipc).await {
            let url = format!("http://{}:{}/api/media/list?limit=500", host, port);
            if let Ok(resp) = self.http.get(&url).bearer_auth(&token).send().await {
                if resp.status().is_success() {
                    if let Ok(parsed) = resp.json::<RemoteMediaListResponse>().await {
                        self.save_cached_entries(&parsed.items);
                        let items: Vec<MediaItem> =
                            parsed.items.into_iter().map(entry_to_media_item).collect();
                        let count = items.len();
                        return PixelSyncResult {
                            online: true,
                            items,
                            cached_count: self.count_cached_thumbs(),
                            detail: format!("Connected · {} item{}", count, if count == 1 { "" } else { "s" }),
                        };
                    }
                }
            }
        }
        let cached = self.load_cached_items();
        let cached_count = self.count_cached_thumbs();
        let detail = if cached.is_empty() {
            "Pixel offline — connect Pixel in Ecosystem Hub".to_string()
        } else {
            "Pixel offline — showing cached thumbnails".to_string()
        };
        PixelSyncResult {
            online: false,
            items: cached,
            cached_count,
            detail,
        }
    }

    pub async fn get_thumbnail(&self, id: &str) -> Result<(Vec<u8>, String), String> {
        if !is_safe_pixel_id(id) {
            return Err("Invalid Pixel media id".to_string());
        }
        if let Some(hit) = self.find_cached_thumb(id) {
            return Ok(hit);
        }
        let (host, port, token) = self
            .stream_endpoint()
            .ok_or_else(|| "Pixel offline".to_string())?;
        let url = format!("http://{}:{}/api/media/thumb/{}", host, port, id);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(&token)
            .send()
            .await
            .map_err(|e| format!("Thumbnail fetch failed: {}", e))?;
        if !resp.status().is_success() {
            return Err(format!("Thumbnail HTTP {}", resp.status()));
        }
        let mime = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("image/jpeg")
            .split(';')
            .next()
            .unwrap_or("image/jpeg")
            .trim()
            .to_string();
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("Thumbnail read failed: {}", e))?
            .to_vec();
        let ext = match mime.as_str() {
            "image/png" => "png",
            "image/svg+xml" => "svg",
            "image/webp" => "webp",
            _ => "jpg",
        };
        let _ = std::fs::create_dir_all(self.cache_dir.join("thumbs"));
        let _ = std::fs::write(self.thumb_path(id, ext), &bytes);
        Ok((bytes, mime))
    }

    pub async fn materialize_local_file(&self, id: &str, name: &str) -> Result<PathBuf, String> {
        if !is_safe_pixel_id(id) {
            return Err("Invalid Pixel media id".to_string());
        }
        let clean_name = sanitize_filename(name);
        let dest = self
            .cache_dir
            .join("files")
            .join(format!("{}_{}", id, clean_name));
        if dest.is_file() {
            return Ok(dest);
        }
        let (host, port, token) = self
            .stream_endpoint()
            .ok_or_else(|| "Pixel offline — cannot fetch full file".to_string())?;
        let url = format!("http://{}:{}/api/media/file/{}", host, port, id);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(&token)
            .send()
            .await
            .map_err(|e| format!("Media fetch failed: {}", e))?;
        if !resp.status().is_success() {
            return Err(format!("Media HTTP {}", resp.status()));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("Media read failed: {}", e))?;
        let _ = std::fs::create_dir_all(self.cache_dir.join("files"));
        let tmp = dest.with_extension("part");
        std::fs::write(&tmp, &bytes).map_err(|e| format!("Cache write failed: {}", e))?;
        std::fs::rename(&tmp, &dest).map_err(|e| format!("Cache commit failed: {}", e))?;
        Ok(dest)
    }

    pub async fn get_full_image_bytes(&self, id: &str, name: &str) -> Result<(Vec<u8>, String), String> {
        let local = self.materialize_local_file(id, name).await?;
        let bytes = std::fs::read(&local).map_err(|e| format!("Read failed: {}", e))?;
        let ext = local.extension().and_then(|s| s.to_str()).unwrap_or("jpg");
        Ok((bytes, mime_from_ext(ext)))
    }

    pub async fn save_to_pc(&self, id: &str, name: &str) -> Result<String, String> {
        let base = dirs::picture_dir()
            .or_else(|| dirs::home_dir().map(|h| h.join("Pictures")))
            .ok_or_else(|| "Pictures directory unavailable".to_string())?;
        let out_dir = base.join("Ecosystem").join("Pixel");
        self.save_to_dir(id, name, &out_dir).await
    }

    pub async fn save_to_dir(&self, id: &str, name: &str, out_dir: &Path) -> Result<String, String> {
        let src = self.materialize_local_file(id, name).await?;
        std::fs::create_dir_all(out_dir).map_err(|e| format!("Create dir failed: {}", e))?;
        let dest = unique_dest_path(out_dir, name);
        std::fs::copy(&src, &dest).map_err(|e| format!("Save failed: {}", e))?;
        Ok(dest.to_string_lossy().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn pixel_path_helpers_roundtrip_and_block_traversal() {
        let id = "a1b2c3d4e5f60718293a4b5c";
        let uri = make_pixel_path(id, "My Photo 1.jpg");
        assert!(is_pixel_path(&uri));
        assert_eq!(
            parse_pixel_path(&uri),
            Some((id.to_string(), "My Photo 1.jpg".to_string()))
        );
        assert_eq!(parse_pixel_path("pixel://../etc/passwd"), None);
        assert_eq!(parse_pixel_path("pixel://short/a.jpg"), None);
        assert_eq!(sanitize_filename("../../evil.png"), "evil.png");
    }

    #[tokio::test]
    async fn offline_fallback_loads_cached_index_and_thumbs() {
        let dir = std::env::temp_dir().join(format!("eco-pixel-off-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mgr = PixelMediaManager::new(&dir);
        let id = "0123456789abcdef01234567";
        mgr.save_cached_entries(&[RemoteMediaEntry {
            id: id.to_string(),
            name: "IMG_1.jpg".to_string(),
            folder: "DCIM/Camera".to_string(),
            rel_path: "DCIM/Camera/IMG_1.jpg".to_string(),
            ext: "jpg".to_string(),
            kind: "image".to_string(),
            mime_type: "image/jpeg".to_string(),
            size_bytes: 1234,
            modified_at: 1_700_000_000,
        }]);
        std::fs::write(mgr.thumb_path(id, "jpg"), [0xFFu8, 0xD8, 0x01, 0x02]).unwrap();

        let res = mgr.sync_library_using_current_endpoint().await;
        assert!(!res.online);
        assert_eq!(res.items.len(), 1);
        assert_eq!(res.cached_count, 1);
        assert!(res.detail.contains("offline"));

        let (bytes, mime) = mgr.get_thumbnail(id).await.unwrap();
        assert_eq!(mime, "image/jpeg");
        assert_eq!(bytes, vec![0xFF, 0xD8, 0x01, 0x02]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn sync_and_cache_against_mock_http_server() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let token = "secret-pixel-token".to_string();
        let id = "deadbeefcafebabe00112233";
        let expected_auth = format!("Bearer {}", token);

        std::thread::spawn(move || {
            for incoming in listener.incoming().take(3) {
                let Ok(mut s) = incoming else { break };
                let mut buf = [0u8; 2048];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                assert!(
                    req.to_ascii_lowercase()
                        .contains(&format!("authorization: {}", expected_auth.to_ascii_lowercase())),
                    "missing bearer header in: {}",
                    req
                );
                let (ct, body): (&str, Vec<u8>) = if req.starts_with("GET /api/media/list") {
                    (
                        "application/json",
                        format!(
                            r#"{{"items":[{{"id":"{}","name":"trip.jpg","folder":"DCIM/Camera","rel_path":"DCIM/Camera/trip.jpg","ext":"jpg","kind":"image","mime_type":"image/jpeg","size_bytes":4,"modified_at":1700000000}}],"total":1}}"#,
                            id
                        )
                        .into_bytes(),
                    )
                } else if req.starts_with("GET /api/media/thumb/") {
                    ("image/jpeg", vec![0xFF, 0xD8, 0xAA, 0xBB])
                } else {
                    ("image/jpeg", vec![0xFF, 0xD8, 0xCC, 0xDD, 0xEE])
                };
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    ct,
                    body.len()
                );
                let _ = s.write_all(head.as_bytes());
                let _ = s.write_all(&body);
                let _ = s.flush();
            }
        });

        let dir = std::env::temp_dir().join(format!("eco-pixel-mock-{}", std::process::id()));
        let saved_dir = dir.join("saved");
        let _ = std::fs::remove_dir_all(&dir);
        let mgr = PixelMediaManager::new(&dir);
        mgr.set_endpoint_for_test(Some(PixelEndpoint {
            online: true,
            host: Some("127.0.0.1".to_string()),
            port: Some(port),
            username: Some("ecosystem".to_string()),
            token: Some(token),
            roots: vec!["DCIM".to_string()],
        }));

        let sync = mgr.sync_library_using_current_endpoint().await;
        assert!(sync.online);
        assert_eq!(sync.items.len(), 1);
        assert!(is_pixel_path(&sync.items[0].path));

        let (tbytes, tmime) = mgr.get_thumbnail(id).await.unwrap();
        assert_eq!(tmime, "image/jpeg");
        assert_eq!(tbytes, vec![0xFF, 0xD8, 0xAA, 0xBB]);

        let saved_path = mgr.save_to_dir(id, "trip.jpg", &saved_dir).await.unwrap();
        assert_eq!(std::fs::read(&saved_path).unwrap(), vec![0xFF, 0xD8, 0xCC, 0xDD, 0xEE]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
