use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use tauri::http::Response;
use url::Url;

use crate::scanner;
use crate::thumbnails::mime_for_path;

/// 2 MiB default chunk for open-ended HTTP Range requests so WebKitGTK/GStreamer
/// can seek instantly without buffering entire large videos into RAM.
pub const MAX_RANGE_CHUNK: u64 = 2 * 1024 * 1024;
const HARD_RANGE_CAP: u64 = 4 * 1024 * 1024;
const FULL_RESPONSE_LIMIT: u64 = 8 * 1024 * 1024;

/// Parses an HTTP `Range` header of the form `bytes=start-end`, `bytes=start-`, or `bytes=-suffix`.
/// Returns `None` if the header does not use `bytes=`, `Some(Err(()))` if unsatisfiable.
pub fn parse_range_header(header: &str, file_len: u64) -> Option<Result<(u64, u64), ()>> {
    let spec = header.trim().strip_prefix("bytes=")?;
    // Handle only the first range if multiple are requested.
    let first = spec.split(',').next()?.trim();
    if file_len == 0 {
        return Some(Err(()));
    }
    let (start_s, end_s) = first.split_once('-')?;
    let start_s = start_s.trim();
    let end_s = end_s.trim();

    if start_s.is_empty() {
        // Suffix range: bytes=-N
        let suffix: u64 = match end_s.parse() {
            Ok(v) if v > 0 => v,
            _ => return Some(Err(())),
        };
        let len = suffix.min(file_len).min(HARD_RANGE_CAP);
        let start = file_len - len;
        let end = file_len - 1;
        return Some(Ok((start, end)));
    }

    let start: u64 = match start_s.parse() {
        Ok(v) => v,
        Err(_) => return Some(Err(())),
    };
    if start >= file_len {
        return Some(Err(()));
    }

    let end = if end_s.is_empty() {
        (start.saturating_add(MAX_RANGE_CHUNK - 1)).min(file_len - 1)
    } else {
        let parsed_end: u64 = match end_s.parse() {
            Ok(v) => v,
            Err(_) => return Some(Err(())),
        };
        if parsed_end < start {
            return Some(Err(()));
        }
        parsed_end
            .min(file_len - 1)
            .min(start.saturating_add(HARD_RANGE_CAP - 1))
    };

    Some(Ok((start, end)))
}

fn read_slice(file: &mut File, start: u64, end: u64) -> std::io::Result<Vec<u8>> {
    let len = (end - start + 1) as usize;
    file.seek(SeekFrom::Start(start))?;
    let mut buf = vec![0u8; len];
    let mut total = 0usize;
    while total < len {
        let n = file.read(&mut buf[total..])?;
        if n == 0 {
            break;
        }
        total += n;
    }
    buf.truncate(total);
    Ok(buf)
}

/// Handles `media://localhost/?path=...` requests with HTTP `Range` (`206 Partial Content`)
/// support for smooth, low-RAM video playback and scrubbing in WebKitGTK.
pub fn handle_media_protocol(
    method: &str,
    uri_str: &str,
    range_header: Option<&str>,
) -> Response<Vec<u8>> {
    let parsed = match Url::parse(uri_str) {
        Ok(u) => u,
        Err(_) => return Response::builder().status(400).body(Vec::new()).unwrap(),
    };
    let target_path = parsed
        .query_pairs()
        .find(|(k, _)| k == "path")
        .map(|(_, v)| v.to_string());
    let Some(raw_path) = target_path else {
        return Response::builder().status(400).body(Vec::new()).unwrap();
    };

    let p = PathBuf::from(&raw_path);
    if !p.is_file() || !scanner::is_supported_media(&p) {
        return Response::builder().status(404).body(Vec::new()).unwrap();
    }

    let meta = match std::fs::metadata(&p) {
        Ok(m) => m,
        Err(_) => return Response::builder().status(404).body(Vec::new()).unwrap(),
    };
    let file_len = meta.len();
    let content_type = mime_for_path(&p);

    if method.eq_ignore_ascii_case("HEAD") {
        return Response::builder()
            .status(200)
            .header("Content-Type", content_type)
            .header("Accept-Ranges", "bytes")
            .header("Content-Length", file_len.to_string())
            .header("Cache-Control", "no-cache")
            .body(Vec::new())
            .unwrap();
    }

    let mut file = match File::open(&p) {
        Ok(f) => f,
        Err(_) => return Response::builder().status(500).body(Vec::new()).unwrap(),
    };

    if let Some(raw_range) = range_header {
        match parse_range_header(raw_range, file_len) {
            Some(Ok((start, end))) => match read_slice(&mut file, start, end) {
                Ok(buf) => {
                    let actual_end = if buf.is_empty() {
                        start
                    } else {
                        start + buf.len() as u64 - 1
                    };
                    Response::builder()
                        .status(206)
                        .header("Content-Type", content_type)
                        .header("Accept-Ranges", "bytes")
                        .header(
                            "Content-Range",
                            format!("bytes {}-{}/{}", start, actual_end, file_len),
                        )
                        .header("Content-Length", buf.len().to_string())
                        .header("Cache-Control", "no-cache")
                        .body(buf)
                        .unwrap()
                }
                Err(_) => Response::builder().status(500).body(Vec::new()).unwrap(),
            },
            Some(Err(())) => Response::builder()
                .status(416)
                .header("Accept-Ranges", "bytes")
                .header("Content-Range", format!("bytes */{}", file_len))
                .body(Vec::new())
                .unwrap(),
            None => serve_unranged(&mut file, file_len, content_type),
        }
    } else {
        serve_unranged(&mut file, file_len, content_type)
    }
}

fn serve_unranged(file: &mut File, file_len: u64, content_type: &'static str) -> Response<Vec<u8>> {
    if file_len <= FULL_RESPONSE_LIMIT {
        let mut buf = Vec::with_capacity(file_len as usize);
        match file.read_to_end(&mut buf) {
            Ok(_) => Response::builder()
                .status(200)
                .header("Content-Type", content_type)
                .header("Accept-Ranges", "bytes")
                .header("Content-Length", buf.len().to_string())
                .header("Cache-Control", "no-cache")
                .body(buf)
                .unwrap(),
            Err(_) => Response::builder().status(500).body(Vec::new()).unwrap(),
        }
    } else {
        let end = (MAX_RANGE_CHUNK - 1).min(file_len - 1);
        match read_slice(file, 0, end) {
            Ok(buf) => {
                let actual_end = if buf.is_empty() { 0 } else { buf.len() as u64 - 1 };
                Response::builder()
                    .status(206)
                    .header("Content-Type", content_type)
                    .header("Accept-Ranges", "bytes")
                    .header(
                        "Content-Range",
                        format!("bytes 0-{}/{}", actual_end, file_len),
                    )
                    .header("Content-Length", buf.len().to_string())
                    .header("Cache-Control", "no-cache")
                    .body(buf)
                    .unwrap()
            }
            Err(_) => Response::builder().status(500).body(Vec::new()).unwrap(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded_uri(path: &std::path::Path) -> String {
        let enc = url::form_urlencoded::byte_serialize(path.to_string_lossy().as_bytes())
            .collect::<String>();
        format!("media://localhost/?path={}", enc)
    }

    #[test]
    fn handles_full_head_partial_suffix_invalid_and_non_media() {
        let dir = std::env::temp_dir().join(format!("eco-gal-media-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let vid = dir.join("sample.mp4");
        let payload: Vec<u8> = (0..100u8).collect();
        std::fs::write(&vid, &payload).unwrap();

        let txt = dir.join("notes.txt");
        std::fs::write(&txt, b"secret").unwrap();

        let uri = encoded_uri(&vid);

        // Full 200 OK for small file
        let r_full = handle_media_protocol("GET", &uri, None);
        assert_eq!(r_full.status(), 200);
        assert_eq!(
            r_full.headers().get("Content-Type").and_then(|v| v.to_str().ok()),
            Some("video/mp4")
        );
        assert_eq!(
            r_full.headers().get("Accept-Ranges").and_then(|v| v.to_str().ok()),
            Some("bytes")
        );
        assert_eq!(r_full.body(), &payload);

        // HEAD returns metadata with empty body
        let r_head = handle_media_protocol("HEAD", &uri, None);
        assert_eq!(r_head.status(), 200);
        assert_eq!(
            r_head.headers().get("Content-Length").and_then(|v| v.to_str().ok()),
            Some("100")
        );
        assert!(r_head.body().is_empty());

        // Explicit range 10-19
        let r_part = handle_media_protocol("GET", &uri, Some("bytes=10-19"));
        assert_eq!(r_part.status(), 206);
        assert_eq!(
            r_part.headers().get("Content-Range").and_then(|v| v.to_str().ok()),
            Some("bytes 10-19/100")
        );
        assert_eq!(r_part.body(), &payload[10..20]);

        // Open-ended range 90-
        let r_open = handle_media_protocol("GET", &uri, Some("bytes=90-"));
        assert_eq!(r_open.status(), 206);
        assert_eq!(
            r_open.headers().get("Content-Range").and_then(|v| v.to_str().ok()),
            Some("bytes 90-99/100")
        );
        assert_eq!(r_open.body(), &payload[90..100]);

        // Suffix range -10
        let r_suf = handle_media_protocol("GET", &uri, Some("bytes=-10"));
        assert_eq!(r_suf.status(), 206);
        assert_eq!(
            r_suf.headers().get("Content-Range").and_then(|v| v.to_str().ok()),
            Some("bytes 90-99/100")
        );
        assert_eq!(r_suf.body(), &payload[90..100]);

        // Out-of-bounds range -> 416
        let r_bad = handle_media_protocol("GET", &uri, Some("bytes=200-300"));
        assert_eq!(r_bad.status(), 416);
        assert_eq!(
            r_bad.headers().get("Content-Range").and_then(|v| v.to_str().ok()),
            Some("bytes */100")
        );

        // Non-media file rejected with 404
        let r_txt = handle_media_protocol("GET", &encoded_uri(&txt), None);
        assert_eq!(r_txt.status(), 404);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
