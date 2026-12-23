use arboard::{Clipboard, ImageData};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use image::{ImageFormat, RgbaImage};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::VecDeque;
use std::io::{Cursor, Write};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast;

use crate::desktop_notify;
use crate::protocol::{EcosystemEvent, WireEnvelope};

/// Cap encoded clipboard image payloads at 512 KiB so the full AEAD frame stays well under 1 MiB.
pub const MAX_CLIPBOARD_IMAGE_B64_BYTES: usize = 512 * 1024;
pub const MAX_CLIPBOARD_HISTORY: usize = 30;

#[derive(Debug, Clone)]
struct ClipboardHistoryEntry {
    id: String,
    mime_type: String,
    payload: String,
    timestamp: u64,
    pinned: bool,
    source: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClipboardHistorySummary {
    pub id: String,
    pub mime_type: String,
    pub preview: String,
    pub is_url: bool,
    pub timestamp: u64,
    pub pinned: bool,
    pub source: String,
    pub text_payload: Option<String>,
}

#[derive(Default)]
pub struct ClipboardHistoryStore {
    entries: Mutex<VecDeque<ClipboardHistoryEntry>>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn make_preview(mime_type: &str, payload: &str) -> (String, bool, Option<String>) {
    if mime_type.starts_with("image/") {
        return (format!("Image ({})", mime_type), false, None);
    }
    let trimmed = payload.trim();
    let is_url = desktop_notify::is_safe_web_url(trimmed);
    let single_line: String = trimmed
        .chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .take(180)
        .collect();
    let preview = if trimmed.chars().count() > 180 {
        format!("{}…", single_line)
    } else {
        single_line
    };
    let text_payload = if payload.len() <= 8192 {
        Some(payload.to_string())
    } else {
        None
    };
    (preview, is_url, text_payload)
}

impl ClipboardHistoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&self, mime_type: &str, payload: &str, content_hash: &str, source: &str) {
        if payload.trim().is_empty() || content_hash.is_empty() {
            return;
        }
        let Ok(mut entries) = self.entries.lock() else {
            return;
        };
        let mut pinned = false;
        if let Some(idx) = entries.iter().position(|e| e.id == content_hash) {
            if let Some(existing) = entries.remove(idx) {
                pinned = existing.pinned;
            }
        }
        entries.push_front(ClipboardHistoryEntry {
            id: content_hash.to_string(),
            mime_type: mime_type.to_string(),
            payload: payload.to_string(),
            timestamp: now_ms(),
            pinned,
            source: source.to_string(),
        });
        while entries.len() > MAX_CLIPBOARD_HISTORY {
            if let Some(evict_idx) = entries.iter().rposition(|e| !e.pinned) {
                entries.remove(evict_idx);
            } else {
                break;
            }
        }
    }

    pub fn list_summaries(&self) -> Vec<ClipboardHistorySummary> {
        let Ok(entries) = self.entries.lock() else {
            return Vec::new();
        };
        let mut pinned_list = Vec::new();
        let mut regular_list = Vec::new();
        for e in entries.iter() {
            let (preview, is_url, text_payload) = make_preview(&e.mime_type, &e.payload);
            let summary = ClipboardHistorySummary {
                id: e.id.clone(),
                mime_type: e.mime_type.clone(),
                preview,
                is_url,
                timestamp: e.timestamp,
                pinned: e.pinned,
                source: e.source.clone(),
                text_payload,
            };
            if e.pinned {
                pinned_list.push(summary);
            } else {
                regular_list.push(summary);
            }
        }
        pinned_list.extend(regular_list);
        pinned_list
    }

    pub fn toggle_pin(&self, id: &str) -> bool {
        let Ok(mut entries) = self.entries.lock() else {
            return false;
        };
        if let Some(entry) = entries.iter_mut().find(|e| e.id == id) {
            entry.pinned = !entry.pinned;
            return entry.pinned;
        }
        false
    }

    pub fn get(&self, id: &str) -> Option<(String, String, String)> {
        let entries = self.entries.lock().ok()?;
        entries
            .iter()
            .find(|e| e.id == id)
            .map(|e| (e.mime_type.clone(), e.payload.clone(), e.id.clone()))
    }

    pub fn clear_unpinned(&self) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.retain(|e| e.pinned);
        }
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Normalizes Windows CRLF line endings to LF before hashing so cross-platform
/// clipboard sync (`Windows <-> Linux/Android`) does not echo back on `\r\n` drift.
pub fn normalize_text_for_hash(text: &str) -> Cow<'_, str> {
    if text.contains('\r') {
        Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(text)
    }
}

pub fn text_content_hash(text: &str) -> String {
    sha256_hex(normalize_text_for_hash(text).as_bytes())
}

fn with_clipboard_retry<F>(clipboard: &Arc<Mutex<Option<Clipboard>>>, mut op: F) -> bool
where
    F: FnMut(&mut Clipboard) -> Result<(), arboard::Error>,
{
    for attempt in 0..3 {
        if let Ok(mut guard) = clipboard.lock() {
            if let Some(ref mut cb) = *guard {
                if op(cb).is_ok() {
                    return true;
                }
            } else {
                return false;
            }
        }
        if attempt < 2 {
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    false
}

/// Encodes raw RGBA pixels from `arboard::ImageData` into PNG (or downscaled JPEG if PNG is too big).
/// Returns `(mime_type, base64_payload, sha256_hex)`.
pub fn encode_rgba_for_clipboard(
    width: usize,
    height: usize,
    rgba: &[u8],
) -> Option<(String, String, String)> {
    let img = RgbaImage::from_raw(width as u32, height as u32, rgba.to_vec())?;
    let mut dyn_img = image::DynamicImage::ImageRgba8(img);

    // Downscale giant screenshots so clipboard sync stays snappy over Wi-Fi
    if dyn_img.width() > 1600 || dyn_img.height() > 1600 {
        dyn_img = dyn_img.thumbnail(1600, 1600);
    }

    let mut png_bytes = Vec::new();
    if dyn_img
        .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .is_ok()
    {
        let b64 = BASE64.encode(&png_bytes);
        if b64.len() <= MAX_CLIPBOARD_IMAGE_B64_BYTES {
            return Some(("image/png".to_string(), b64, sha256_hex(&png_bytes)));
        }
    }

    // Fallback to JPEG if PNG exceeded 512 KiB
    let rgb = dyn_img.to_rgb8();
    let mut jpg_bytes = Vec::new();
    if image::DynamicImage::ImageRgb8(rgb)
        .write_to(&mut Cursor::new(&mut jpg_bytes), ImageFormat::Jpeg)
        .is_ok()
    {
        let b64 = BASE64.encode(&jpg_bytes);
        if b64.len() <= MAX_CLIPBOARD_IMAGE_B64_BYTES {
            return Some(("image/jpeg".to_string(), b64, sha256_hex(&jpg_bytes)));
        }
    }

    None
}

/// Decodes a base64-encoded PNG/JPEG clipboard payload into RGBA bytes for `arboard::Clipboard::set_image`.
pub fn decode_clipboard_image(b64: &str) -> Option<(usize, usize, Vec<u8>, String)> {
    if b64.len() > MAX_CLIPBOARD_IMAGE_B64_BYTES {
        return None;
    }
    let raw = BASE64.decode(b64).ok()?;
    let hash = sha256_hex(&raw);
    let dyn_img = image::load_from_memory(&raw).ok()?;
    let rgba = dyn_img.to_rgba8();
    let (w, h) = rgba.dimensions();
    Some((w as usize, h as usize, rgba.into_raw(), hash))
}

#[cfg(target_os = "linux")]
fn is_wayland_session() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
}

#[cfg(target_os = "linux")]
fn wayland_get_text() -> Option<String> {
    if !is_wayland_session() {
        return None;
    }
    let primary = Command::new("wl-paste")
        .args(["--no-newline", "--type", "text/plain;charset=utf-8"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    if let Ok(out) = primary {
        if out.status.success() {
            if let Ok(txt) = String::from_utf8(out.stdout) {
                if !txt.is_empty() {
                    return Some(txt);
                }
            }
        }
    }
    let fallback = Command::new("wl-paste")
        .args(["--no-newline"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !fallback.status.success() {
        return None;
    }
    let txt = String::from_utf8(fallback.stdout).ok()?;
    if txt.is_empty() {
        None
    } else {
        Some(txt)
    }
}

#[cfg(target_os = "linux")]
fn wayland_get_image_rgba() -> Option<(usize, usize, Vec<u8>)> {
    if !is_wayland_session() {
        return None;
    }
    let types_out = Command::new("wl-paste")
        .args(["--list-types"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !types_out.status.success() {
        return None;
    }
    let types = String::from_utf8_lossy(&types_out.stdout);
    let mime = if types.lines().any(|l| l.trim() == "image/png") {
        "image/png"
    } else if types.lines().any(|l| l.trim() == "image/jpeg") {
        "image/jpeg"
    } else {
        return None;
    };
    let img_out = Command::new("wl-paste")
        .args(["--type", mime])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !img_out.status.success() || img_out.stdout.is_empty() {
        return None;
    }
    let dyn_img = image::load_from_memory(&img_out.stdout).ok()?;
    let rgba = dyn_img.to_rgba8();
    let (w, h) = rgba.dimensions();
    Some((w as usize, h as usize, rgba.into_raw()))
}

#[cfg(target_os = "linux")]
fn wayland_set_bytes(mime: &str, bytes: &[u8]) -> bool {
    if !is_wayland_session() {
        return false;
    }
    let Ok(mut child) = Command::new("wl-copy")
        .args(["--type", mime])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        if stdin.write_all(bytes).is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return false;
        }
    }
    child.wait().map(|s| s.success()).unwrap_or(false)
}

/// Decodes raw PNG/JPEG bytes and applies them directly to the OS clipboard with echo suppression.
pub fn apply_remote_image_bytes(
    clipboard: &Arc<Mutex<Option<Clipboard>>>,
    last_remote_hash: &Arc<Mutex<Option<String>>>,
    raw_bytes: &[u8],
) -> bool {
    let raw_hash = sha256_hex(raw_bytes);
    let Ok(dyn_img) = image::load_from_memory(raw_bytes) else {
        return false;
    };
    let mut png_bytes = Vec::new();
    let _ = dyn_img.write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png);
    let rgba = dyn_img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let raw_rgba = rgba.into_raw();
    let rgba_hash = sha256_hex(&raw_rgba);
    if let Ok(mut last) = last_remote_hash.lock() {
        *last = Some(format!("{}|{}", raw_hash, rgba_hash));
    }
    #[cfg(target_os = "linux")]
    if !png_bytes.is_empty() && wayland_set_bytes("image/png", &png_bytes) {
        return true;
    }
    if let Ok(mut guard) = clipboard.lock() {
        if let Some(ref mut cb) = *guard {
            let img_data = ImageData {
                width: w as usize,
                height: h as usize,
                bytes: Cow::Owned(raw_rgba),
            };
            return cb.set_image(img_data).is_ok();
        }
    }
    false
}

/// Snapshot of the local clipboard before temporary paste-injection (`text_input` / `desk_signature`).
#[derive(Clone, Debug)]
pub enum ClipboardSnapshot {
    Empty,
    Text(String),
    ImagePng(Vec<u8>),
}

/// Safely snapshots the current local clipboard (text or PNG image). Returns `Empty` for empty or
/// unsupported binary MIME types without failing.
pub fn snapshot_clipboard(clipboard: &Arc<Mutex<Option<Clipboard>>>) -> ClipboardSnapshot {
    #[cfg(target_os = "linux")]
    if is_wayland_session() {
        if let Some(types_out) = Command::new("wl-paste")
            .args(["--list-types"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
        {
            if types_out.status.success() {
                let types = String::from_utf8_lossy(&types_out.stdout);
                let has_text = types
                    .lines()
                    .any(|l| l.trim().starts_with("text/plain") || l.trim() == "UTF8_STRING");
                if has_text {
                    if let Some(txt) = wayland_get_text() {
                        return ClipboardSnapshot::Text(txt);
                    }
                }
                if types.lines().any(|l| l.trim() == "image/png") {
                    if let Ok(img_out) = Command::new("wl-paste")
                        .args(["--type", "image/png"])
                        .stdin(Stdio::null())
                        .stderr(Stdio::null())
                        .output()
                    {
                        if img_out.status.success()
                            && !img_out.stdout.is_empty()
                            && img_out.stdout.len() <= 2 * 1024 * 1024
                        {
                            return ClipboardSnapshot::ImagePng(img_out.stdout);
                        }
                    }
                }
                return ClipboardSnapshot::Empty;
            }
        }
    }

    if let Ok(mut guard) = clipboard.lock() {
        if let Some(ref mut cb) = *guard {
            if let Ok(txt) = cb.get_text() {
                if !txt.is_empty() {
                    return ClipboardSnapshot::Text(txt);
                }
            }
        }
    }
    ClipboardSnapshot::Empty
}

/// Sets clipboard text while updating `last_remote_hash` so clipboard sync does not echo.
pub fn set_clipboard_text_suppressed(
    clipboard: &Arc<Mutex<Option<Clipboard>>>,
    last_remote_hash: &Arc<Mutex<Option<String>>>,
    text: &str,
) -> bool {
    let hash = text_content_hash(text);
    if let Ok(mut last) = last_remote_hash.lock() {
        *last = Some(hash);
    }
    #[cfg(target_os = "linux")]
    if wayland_set_bytes("text/plain;charset=utf-8", text.as_bytes()) {
        return true;
    }
    let owned = text.to_string();
    with_clipboard_retry(clipboard, |cb| cb.set_text(owned.clone()))
}

/// Clears the local clipboard safely without triggering an echo sync.
pub fn clear_clipboard_suppressed(
    clipboard: &Arc<Mutex<Option<Clipboard>>>,
    last_remote_hash: &Arc<Mutex<Option<String>>>,
) {
    if let Ok(mut last) = last_remote_hash.lock() {
        *last = None;
    }
    #[cfg(target_os = "linux")]
    if is_wayland_session() {
        let _ = Command::new("wl-copy")
            .arg("--clear")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        return;
    }
    if let Ok(mut guard) = clipboard.lock() {
        if let Some(ref mut cb) = *guard {
            let _ = cb.clear();
        }
    }
}

/// Restores a previously captured `ClipboardSnapshot` without triggering clipboard sync echoes.
pub fn restore_clipboard_snapshot(
    clipboard: &Arc<Mutex<Option<Clipboard>>>,
    last_remote_hash: &Arc<Mutex<Option<String>>>,
    snapshot: &ClipboardSnapshot,
) {
    match snapshot {
        ClipboardSnapshot::Empty => clear_clipboard_suppressed(clipboard, last_remote_hash),
        ClipboardSnapshot::Text(txt) => {
            let _ = set_clipboard_text_suppressed(clipboard, last_remote_hash, txt);
        }
        ClipboardSnapshot::ImagePng(bytes) => {
            let _ = apply_remote_image_bytes(clipboard, last_remote_hash, bytes);
        }
    }
}

/// Copies SVG bytes onto the Wayland clipboard (`image/svg+xml`) with echo suppression.
pub fn set_clipboard_svg_bytes(
    last_remote_hash: &Arc<Mutex<Option<String>>>,
    svg_bytes: &[u8],
) -> bool {
    let hash = sha256_hex(svg_bytes);
    if let Ok(mut last) = last_remote_hash.lock() {
        *last = Some(hash);
    }
    #[cfg(target_os = "linux")]
    {
        return wayland_set_bytes("image/svg+xml", svg_bytes);
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// Applies an incoming remote clipboard payload (text or PNG/JPEG image) to the local OS clipboard,
/// recording its SHA-256 digest in `last_remote_clipboard` to prevent echo feedback loops.
pub fn apply_remote_clipboard(
    clipboard: &Arc<Mutex<Option<Clipboard>>>,
    last_remote_hash: &Arc<Mutex<Option<String>>>,
    mime_type: &str,
    payload: &str,
    declared_hash: Option<&str>,
) {
    if mime_type.starts_with("image/") {
        if let Some((w, h, rgba, raw_hash)) = decode_clipboard_image(payload) {
            let rgba_hash = sha256_hex(&rgba);
            if let Ok(mut last) = last_remote_hash.lock() {
                // Store both raw hash and decoded RGBA hash marker
                *last = Some(format!("{}|{}", declared_hash.unwrap_or(&raw_hash), rgba_hash));
            }
            #[cfg(target_os = "linux")]
            if let Ok(raw) = BASE64.decode(payload) {
                if wayland_set_bytes(mime_type, &raw) {
                    println!(
                        "[Ecosystem] Synced remote {} ({}x{}) to Wayland PC clipboard",
                        mime_type, w, h
                    );
                    return;
                }
            }
            if let Ok(mut guard) = clipboard.lock() {
                if let Some(ref mut cb) = *guard {
                    let img_data = ImageData {
                        width: w,
                        height: h,
                        bytes: Cow::Owned(rgba),
                    };
                    if cb.set_image(img_data).is_ok() {
                        println!("[Ecosystem] Synced remote {} ({}x{}) to PC clipboard", mime_type, w, h);
                    }
                }
            }
        }
        return;
    }

    let hash = declared_hash
        .map(String::from)
        .unwrap_or_else(|| text_content_hash(payload));
    let normalized_hash = text_content_hash(payload);
    if let Ok(mut last) = last_remote_hash.lock() {
        *last = Some(if hash == normalized_hash {
            hash
        } else {
            format!("{}|{}", hash, normalized_hash)
        });
    }
    #[cfg(target_os = "linux")]
    if wayland_set_bytes("text/plain;charset=utf-8", payload.as_bytes()) {
        println!("[Ecosystem] Synced remote text payload to Wayland PC clipboard");
        return;
    }
    let owned = payload.to_string();
    if with_clipboard_retry(clipboard, |cb| cb.set_text(owned.clone())) {
        println!("[Ecosystem] Synced remote text payload to PC clipboard");
    }
}

fn is_remote_hash_echo(last_remote_hash: &Arc<Mutex<Option<String>>>, candidate_hash: &str) -> bool {
    last_remote_hash
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .map(|stored| stored.split('|').any(|part| part == candidate_hash))
        .unwrap_or(false)
}

/// Polls the OS clipboard (both text and PNG/JPEG images), records local history, and
/// broadcasts local updates using SHA-256 content hashes to suppress feedback loops.
pub async fn start_clipboard_watcher(
    device_id: String,
    clipboard: Arc<Mutex<Option<Clipboard>>>,
    last_remote_clipboard: Arc<Mutex<Option<String>>>,
    history: Arc<ClipboardHistoryStore>,
    outbound_tx: broadcast::Sender<String>,
) {
    let mut last_seen_text_hash = String::new();
    let mut last_seen_image_hash = String::new();
    let mut interval = tokio::time::interval(Duration::from_millis(650));

    loop {
        interval.tick().await;

        #[cfg(target_os = "linux")]
        let wayland_snapshot = if is_wayland_session() {
            tokio::task::spawn_blocking(|| {
                let text = wayland_get_text();
                let image = if text.is_none() {
                    wayland_get_image_rgba()
                } else {
                    None
                };
                (text, image)
            })
            .await
            .unwrap_or((None, None))
        } else {
            (None, None)
        };
        #[cfg(not(target_os = "linux"))]
        let wayland_snapshot: (Option<String>, Option<(usize, usize, Vec<u8>)>) = (None, None);

        let (current_text, current_image) = if wayland_snapshot.0.is_some() || wayland_snapshot.1.is_some() {
            wayland_snapshot
        } else {
            let cb_clone = Arc::clone(&clipboard);
            tokio::task::spawn_blocking(move || {
                let Ok(mut guard) = cb_clone.lock() else {
                    return (None, None);
                };
                let Some(ref mut cb) = *guard else {
                    return (None, None);
                };
                let text = cb.get_text().ok().filter(|t| !t.is_empty());
                let image = if text.is_none() {
                    cb.get_image()
                        .ok()
                        .map(|img| (img.width, img.height, img.bytes.into_owned()))
                } else {
                    None
                };
                (text, image)
            })
            .await
            .unwrap_or((None, None))
        };

        if let Some(text) = current_text {
            let text_hash = text_content_hash(&text);
            if text_hash != last_seen_text_hash {
                last_seen_text_hash = text_hash.clone();
                if !is_remote_hash_echo(&last_remote_clipboard, &text_hash) {
                    if let Ok(mut last) = last_remote_clipboard.lock() {
                        *last = None;
                    }
                    println!(
                        "[Ecosystem][Clipboard] Broadcast local PC text ({} bytes)",
                        text.len()
                    );
                    history.record("text/plain", &text, &text_hash, "pc");
                    let envelope = WireEnvelope::new(
                        device_id.clone(),
                        EcosystemEvent::ClipboardSync {
                            mime_type: "text/plain".to_string(),
                            payload: text,
                            content_hash: Some(text_hash),
                        },
                    );
                    if let Ok(serialized) = serde_json::to_string(&envelope) {
                        let _ = outbound_tx.send(serialized);
                    }
                }
            }
            continue;
        }

        if let Some((w, h, rgba)) = current_image {
            let rgba_hash = sha256_hex(&rgba);
            if rgba_hash != last_seen_image_hash {
                last_seen_image_hash = rgba_hash.clone();
                if !is_remote_hash_echo(&last_remote_clipboard, &rgba_hash) {
                    if let Ok(mut last) = last_remote_clipboard.lock() {
                        *last = None;
                    }
                    if let Some((mime, b64, png_hash)) = encode_rgba_for_clipboard(w, h, &rgba) {
                        history.record(&mime, &b64, &png_hash, "pc");
                        let envelope = WireEnvelope::new(
                            device_id.clone(),
                            EcosystemEvent::ClipboardSync {
                                mime_type: mime,
                                payload: b64,
                                content_hash: Some(png_hash),
                            },
                        );
                        if let Ok(serialized) = serde_json::to_string(&envelope) {
                            let _ = outbound_tx.send(serialized);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgba_clipboard_image_roundtrips_through_png_and_hash() {
        // 4x4 solid coral RGBA image
        let mut rgba = Vec::with_capacity(4 * 4 * 4);
        for _ in 0..16 {
            rgba.extend_from_slice(&[200, 80, 50, 255]);
        }
        let (mime, b64, hash) = encode_rgba_for_clipboard(4, 4, &rgba).expect("encode png");
        assert_eq!(mime, "image/png");
        assert_eq!(hash.len(), 64);

        let (w, h, decoded, decoded_hash) = decode_clipboard_image(&b64).expect("decode png");
        assert_eq!((w, h), (4, 4));
        assert_eq!(decoded, rgba);
        assert_eq!(decoded_hash, hash);
    }

    #[test]
    fn clipboard_history_dedups_protects_pinned_items_and_clears_unpinned() {
        let store = ClipboardHistoryStore::new();
        let h_pin = sha256_hex(b"https://ecosystem.local/important");
        store.record("text/plain", "https://ecosystem.local/important", &h_pin, "phone-1");
        assert!(store.toggle_pin(&h_pin));

        for i in 0..40 {
            let text = format!("clipboard item {}", i);
            let h = sha256_hex(text.as_bytes());
            store.record("text/plain", &text, &h, "pc");
        }

        let list = store.list_summaries();
        assert_eq!(list.len(), MAX_CLIPBOARD_HISTORY);
        assert_eq!(list[0].id, h_pin);
        assert!(list[0].pinned);
        assert!(list[0].is_url);

        store.clear_unpinned();
        let remaining = store.list_summaries();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, h_pin);
    }

    #[test]
    fn crlf_and_lf_text_share_echo_suppression_hash() {
        let lf = "line1\nline2\nline3";
        let crlf = "line1\r\nline2\r\nline3";
        assert_eq!(text_content_hash(lf), text_content_hash(crlf));

        let last = Arc::new(Mutex::new(Some(text_content_hash(lf))));
        assert!(is_remote_hash_echo(&last, &text_content_hash(crlf)));
        assert!(!is_remote_hash_echo(&last, &text_content_hash("different")));
    }
}
