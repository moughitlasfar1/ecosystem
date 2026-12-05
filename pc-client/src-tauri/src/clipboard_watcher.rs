use arboard::{Clipboard, ImageData};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use image::{ImageFormat, RgbaImage};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::io::Cursor;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast;

use crate::protocol::{EcosystemEvent, WireEnvelope};

/// Cap encoded clipboard image payloads at 512 KiB so the full AEAD frame stays well under 1 MiB.
pub const MAX_CLIPBOARD_IMAGE_B64_BYTES: usize = 512 * 1024;

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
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
    let rgba = dyn_img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let raw_rgba = rgba.into_raw();
    let rgba_hash = sha256_hex(&raw_rgba);
    if let Ok(mut last) = last_remote_hash.lock() {
        *last = Some(format!("{}|{}", raw_hash, rgba_hash));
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
        .unwrap_or_else(|| sha256_hex(payload.as_bytes()));
    if let Ok(mut last) = last_remote_hash.lock() {
        *last = Some(hash);
    }
    if let Ok(mut guard) = clipboard.lock() {
        if let Some(ref mut cb) = *guard {
            if cb.set_text(payload.to_string()).is_ok() {
                println!("[Ecosystem] Synced remote text payload to PC clipboard");
            }
        }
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

/// Polls the OS clipboard (both text and PNG/JPEG images) and broadcasts local updates
/// using SHA-256 content hashes to suppress feedback loops.
pub async fn start_clipboard_watcher(
    device_id: String,
    clipboard: Arc<Mutex<Option<Clipboard>>>,
    last_remote_clipboard: Arc<Mutex<Option<String>>>,
    outbound_tx: broadcast::Sender<String>,
) {
    let mut last_seen_text_hash = String::new();
    let mut last_seen_image_hash = String::new();
    let mut interval = tokio::time::interval(Duration::from_millis(650));

    loop {
        interval.tick().await;

        let (current_text, current_image) = {
            let Ok(mut guard) = clipboard.lock() else {
                continue;
            };
            let Some(ref mut cb) = *guard else {
                continue;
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
        };

        if let Some(text) = current_text {
            let text_hash = sha256_hex(text.as_bytes());
            if text_hash != last_seen_text_hash {
                last_seen_text_hash = text_hash.clone();
                if !is_remote_hash_echo(&last_remote_clipboard, &text_hash) {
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
                    if let Some((mime, b64, png_hash)) = encode_rgba_for_clipboard(w, h, &rgba) {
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
}
