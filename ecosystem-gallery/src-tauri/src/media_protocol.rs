use rand::RngCore;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use url::Url;

use crate::pixel_media::{is_pixel_path, parse_pixel_path, PixelMediaManager};
use crate::scanner;
use crate::thumbnails::mime_for_path;

const STREAM_CHUNK_SIZE: usize = 64 * 1024;
const MAX_HEADER_BYTES: usize = 16 * 1024;

/// Parses an HTTP `Range` header (`bytes=start-end`, `bytes=start-`, or `bytes=-suffix`)
/// with **no** artificial truncation cap so WebKitGTK/GStreamer streams full large videos cleanly.
/// Returns `None` if the header does not use `bytes=`, `Some(Err(()))` if unsatisfiable.
pub fn parse_range_header(header: &str, file_len: u64) -> Option<Result<(u64, u64), ()>> {
    let spec = header.trim().strip_prefix("bytes=")?;
    let first = spec.split(',').next()?.trim();
    if file_len == 0 {
        return Some(Err(()));
    }
    let (start_s, end_s) = first.split_once('-')?;
    let start_s = start_s.trim();
    let end_s = end_s.trim();

    if start_s.is_empty() {
        let suffix: u64 = match end_s.parse() {
            Ok(v) if v > 0 => v,
            _ => return Some(Err(())),
        };
        let len = suffix.min(file_len);
        return Some(Ok((file_len - len, file_len - 1)));
    }

    let start: u64 = match start_s.parse() {
        Ok(v) => v,
        Err(_) => return Some(Err(())),
    };
    if start >= file_len {
        return Some(Err(()));
    }

    let end = if end_s.is_empty() {
        file_len - 1
    } else {
        let parsed_end: u64 = match end_s.parse() {
            Ok(v) => v,
            Err(_) => return Some(Err(())),
        };
        if parsed_end < start {
            return Some(Err(()));
        }
        parsed_end.min(file_len - 1)
    };

    Some(Ok((start, end)))
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn send_empty_status(stream: &mut TcpStream, status: &str, extra_headers: &str) {
    let resp = format!(
        "HTTP/1.1 {}\r\n{}Content-Length: 0\r\nConnection: close\r\n\r\n",
        status, extra_headers
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

fn read_http_head(stream: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::with_capacity(1024);
    let mut tmp = [0u8; 1024];
    loop {
        match stream.read(&mut tmp) {
            Ok(0) => return None,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
                if buf.len() > MAX_HEADER_BYTES {
                    return None;
                }
            }
            Err(_) => return None,
        }
    }
    String::from_utf8(buf).ok()
}

fn proxy_pixel_stream(
    client: &mut TcpStream,
    method: &str,
    id: &str,
    range_header: Option<&str>,
    host: &str,
    port: u16,
    pixel_token: &str,
) {
    let addr = format!("{}:{}", host, port);
    let Ok(mut upstream) = TcpStream::connect_timeout(
        &match addr.parse() {
            Ok(sa) => sa,
            Err(_) => {
                send_empty_status(client, "502 Bad Gateway", "");
                return;
            }
        },
        Duration::from_secs(4),
    ) else {
        send_empty_status(client, "502 Bad Gateway", "");
        return;
    };
    let _ = upstream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = upstream.set_write_timeout(Some(Duration::from_secs(5)));

    let mut req = format!(
        "{} /api/media/file/{} HTTP/1.1\r\nHost: {}:{}\r\nAuthorization: Bearer {}\r\nConnection: close\r\n",
        method, id, host, port, pixel_token
    );
    if let Some(r) = range_header {
        req.push_str(&format!("Range: {}\r\n", r));
    }
    req.push_str("\r\n");
    if upstream.write_all(req.as_bytes()).is_err() {
        send_empty_status(client, "502 Bad Gateway", "");
        return;
    }
    let _ = upstream.flush();

    let mut buf = vec![0u8; STREAM_CHUNK_SIZE];
    loop {
        match upstream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if client.write_all(&buf[..n]).is_err() {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    let _ = client.flush();
}

fn handle_client(mut stream: TcpStream, expected_token: &str, pixel: &PixelMediaManager) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));

    let Some(head) = read_http_head(&mut stream) else {
        return;
    };
    let mut lines = head.split("\r\n");
    let Some(req_line) = lines.next() else {
        send_empty_status(&mut stream, "400 Bad Request", "");
        return;
    };
    let mut parts = req_line.split_whitespace();
    let (Some(method), Some(target), Some(_http_ver)) =
        (parts.next(), parts.next(), parts.next())
    else {
        send_empty_status(&mut stream, "400 Bad Request", "");
        return;
    };

    if !method.eq_ignore_ascii_case("GET") && !method.eq_ignore_ascii_case("HEAD") {
        send_empty_status(&mut stream, "405 Method Not Allowed", "Allow: GET, HEAD\r\n");
        return;
    }

    let mut range_header: Option<String> = None;
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("range") {
                range_header = Some(v.trim().to_string());
            }
        }
    }

    let Ok(parsed) = Url::parse(&format!("http://127.0.0.1{}", target)) else {
        send_empty_status(&mut stream, "400 Bad Request", "");
        return;
    };
    if parsed.path() != "/stream" {
        send_empty_status(&mut stream, "404 Not Found", "");
        return;
    }

    let mut token: Option<String> = None;
    let mut raw_path: Option<String> = None;
    for (k, v) in parsed.query_pairs() {
        match k.as_ref() {
            "token" => token = Some(v.into_owned()),
            "path" => raw_path = Some(v.into_owned()),
            _ => {}
        }
    }

    let Some(req_token) = token else {
        send_empty_status(&mut stream, "403 Forbidden", "");
        return;
    };
    if !constant_time_eq(req_token.as_bytes(), expected_token.as_bytes()) {
        send_empty_status(&mut stream, "403 Forbidden", "");
        return;
    }

    let Some(path_str) = raw_path else {
        send_empty_status(&mut stream, "400 Bad Request", "");
        return;
    };

    let p = if is_pixel_path(&path_str) {
        let Some((id, name)) = parse_pixel_path(&path_str) else {
            send_empty_status(&mut stream, "400 Bad Request", "");
            return;
        };
        if let Some(cached) = pixel.cached_file_path(&id, &name) {
            cached
        } else {
            let Some((host, port, pixel_token)) = pixel.stream_endpoint() else {
                send_empty_status(&mut stream, "503 Service Unavailable", "");
                return;
            };
            proxy_pixel_stream(
                &mut stream,
                &method.to_ascii_uppercase(),
                &id,
                range_header.as_deref(),
                &host,
                port,
                &pixel_token,
            );
            return;
        }
    } else {
        let local = PathBuf::from(&path_str);
        if !local.is_file() || !scanner::is_supported_media(&local) {
            send_empty_status(&mut stream, "404 Not Found", "");
            return;
        }
        local
    };

    let Ok(meta) = std::fs::metadata(&p) else {
        send_empty_status(&mut stream, "404 Not Found", "");
        return;
    };
    let file_len = meta.len();
    let content_type = mime_for_path(&p);

    if method.eq_ignore_ascii_case("HEAD") {
        let headers = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
            content_type, file_len
        );
        let _ = stream.write_all(headers.as_bytes());
        let _ = stream.flush();
        return;
    }

    let (status_line, start, end, content_range_hdr) = if let Some(ref raw_range) = range_header {
        match parse_range_header(raw_range, file_len) {
            Some(Ok((s, e))) => (
                "206 Partial Content",
                s,
                e,
                format!("Content-Range: bytes {}-{}/{}\r\n", s, e, file_len),
            ),
            Some(Err(())) => {
                send_empty_status(
                    &mut stream,
                    "416 Range Not Satisfiable",
                    &format!(
                        "Accept-Ranges: bytes\r\nContent-Range: bytes */{}\r\n",
                        file_len
                    ),
                );
                return;
            }
            None => ("200 OK", 0, file_len.saturating_sub(1), String::new()),
        }
    } else {
        ("200 OK", 0, file_len.saturating_sub(1), String::new())
    };

    let mut file = match File::open(&p) {
        Ok(f) => f,
        Err(_) => {
            send_empty_status(&mut stream, "500 Internal Server Error", "");
            return;
        }
    };

    let total_len = if file_len == 0 {
        0
    } else {
        end.saturating_sub(start) + 1
    };

    if start > 0 && file.seek(SeekFrom::Start(start)).is_err() {
        send_empty_status(&mut stream, "500 Internal Server Error", "");
        return;
    }

    let headers = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nAccept-Ranges: bytes\r\n{}Content-Length: {}\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
        status_line, content_type, content_range_hdr, total_len
    );
    if stream.write_all(headers.as_bytes()).is_err() {
        return;
    }

    let mut remaining = total_len;
    let mut chunk = vec![0u8; STREAM_CHUNK_SIZE];
    while remaining > 0 {
        let to_read = remaining.min(STREAM_CHUNK_SIZE as u64) as usize;
        match file.read(&mut chunk[..to_read]) {
            Ok(0) => break,
            Ok(n) => {
                if stream.write_all(&chunk[..n]).is_err() {
                    // Client disconnected or aborted during seek — exit cleanly.
                    return;
                }
                remaining -= n as u64;
            }
            Err(_) => return,
        }
    }
    let _ = stream.flush();
}

/// Lightweight token-protected loopback HTTP/1.1 server for streaming local videos & audio
/// to WebKitGTK/GStreamer with true chunked `Range` / `206` / `200` support and near-zero RAM.
pub struct MediaHttpServer {
    port: u16,
    token: String,
}

impl MediaHttpServer {
    pub fn start(pixel: Arc<PixelMediaManager>) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();

        let mut token_bytes = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut token_bytes);
        let token = hex::encode(token_bytes);
        let token_arc = Arc::new(token.clone());

        thread::Builder::new()
            .name("gallery-media-http".to_string())
            .spawn(move || {
                for incoming in listener.incoming() {
                    let Ok(stream) = incoming else {
                        continue;
                    };
                    let _ = stream.set_nodelay(true);
                    let tok = Arc::clone(&token_arc);
                    let px = Arc::clone(&pixel);
                    let _ = thread::Builder::new()
                        .name("gallery-media-conn".to_string())
                        .spawn(move || handle_client(stream, &tok, &px));
                }
            })?;

        Ok(Self { port, token })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn base_stream_url(&self) -> String {
        format!("http://127.0.0.1:{}/stream?token={}", self.port, self.token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send_raw(port: u16, request: &str) -> (String, Vec<u8>) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        s.write_all(request.as_bytes()).unwrap();
        s.flush().unwrap();
        let mut resp = Vec::new();
        s.read_to_end(&mut resp).unwrap();
        let split = resp
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("HTTP header separator");
        let head = String::from_utf8_lossy(&resp[..split]).to_string();
        let body = resp[split + 4..].to_vec();
        (head, body)
    }

    #[test]
    fn parses_ranges_without_truncation_cap() {
        let big = 300 * 1024 * 1024u64;
        assert_eq!(parse_range_header("bytes=0-", big), Some(Ok((0, big - 1))));
        assert_eq!(
            parse_range_header("bytes=100-500", big),
            Some(Ok((100, 500)))
        );
        assert_eq!(
            parse_range_header("bytes=-1024", big),
            Some(Ok((big - 1024, big - 1)))
        );
        assert_eq!(parse_range_header("bytes=314572800-", big), Some(Err(())));
        assert_eq!(parse_range_header("bytes=50-10", big), Some(Err(())));
        assert_eq!(parse_range_header("bytes=-0", big), Some(Err(())));
        assert_eq!(parse_range_header("items=0-1", big), None);
    }

    #[test]
    fn loopback_server_enforces_auth_media_types_and_full_range_streaming() {
        let dir = std::env::temp_dir().join(format!(
            "eco-gal-http-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let vid = dir.join("clip.mp4");
        let payload: Vec<u8> = (0..(150 * 1024)).map(|i| (i % 251) as u8).collect();
        std::fs::write(&vid, &payload).unwrap();

        let txt = dir.join("secret.txt");
        std::fs::write(&txt, b"nope").unwrap();

        let srv = MediaHttpServer::start(Arc::new(PixelMediaManager::new(&dir.join("cache")))).unwrap();
        let port = srv.port();
        let enc_vid = url::form_urlencoded::byte_serialize(vid.to_string_lossy().as_bytes())
            .collect::<String>();
        let enc_txt = url::form_urlencoded::byte_serialize(txt.to_string_lossy().as_bytes())
            .collect::<String>();

        // Missing/wrong token -> 403
        let (h, _) = send_raw(
            port,
            &format!("GET /stream?path={} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", enc_vid),
        );
        assert!(h.starts_with("HTTP/1.1 403"), "got: {h}");

        let (h, _) = send_raw(
            port,
            &format!(
                "GET /stream?token=deadbeef&path={} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
                enc_vid
            ),
        );
        assert!(h.starts_with("HTTP/1.1 403"), "got: {h}");

        // Non-media file -> 404
        let (h, _) = send_raw(
            port,
            &format!(
                "GET /stream?token={}&path={} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
                srv.token, enc_txt
            ),
        );
        assert!(h.starts_with("HTTP/1.1 404"), "got: {h}");

        // POST -> 405
        let (h, _) = send_raw(
            port,
            &format!(
                "POST /stream?token={}&path={} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
                srv.token, enc_vid
            ),
        );
        assert!(h.starts_with("HTTP/1.1 405"), "got: {h}");

        // HEAD -> 200 with Content-Length and empty body
        let (h, b) = send_raw(
            port,
            &format!(
                "HEAD /stream?token={}&path={} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
                srv.token, enc_vid
            ),
        );
        assert!(h.starts_with("HTTP/1.1 200"), "got: {h}");
        assert!(h.contains(&format!("Content-Length: {}", payload.len())));
        assert!(h.contains("Accept-Ranges: bytes"));
        assert!(b.is_empty());

        // Unranged GET -> full 200 OK stream (no truncation!)
        let (h, b) = send_raw(
            port,
            &format!(
                "GET /stream?token={}&path={} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
                srv.token, enc_vid
            ),
        );
        assert!(h.starts_with("HTTP/1.1 200"), "got: {h}");
        assert_eq!(b, payload);

        // Explicit Range -> 206 Partial Content
        let (h, b) = send_raw(
            port,
            &format!(
                "GET /stream?token={}&path={} HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes=100-500\r\n\r\n",
                srv.token, enc_vid
            ),
        );
        assert!(h.starts_with("HTTP/1.1 206"), "got: {h}");
        assert!(h.contains(&format!("Content-Range: bytes 100-500/{}", payload.len())));
        assert_eq!(b, &payload[100..=500]);

        // Open-ended Range -> 206 to EOF
        let (h, b) = send_raw(
            port,
            &format!(
                "GET /stream?token={}&path={} HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes=150000-\r\n\r\n",
                srv.token, enc_vid
            ),
        );
        assert!(h.starts_with("HTTP/1.1 206"), "got: {h}");
        assert!(h.contains(&format!(
            "Content-Range: bytes 150000-{}/{}",
            payload.len() - 1,
            payload.len()
        )));
        assert_eq!(b, &payload[150000..]);

        // Suffix Range -> 206 last 64 bytes
        let (h, b) = send_raw(
            port,
            &format!(
                "GET /stream?token={}&path={} HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes=-64\r\n\r\n",
                srv.token, enc_vid
            ),
        );
        assert!(h.starts_with("HTTP/1.1 206"), "got: {h}");
        assert_eq!(b, &payload[payload.len() - 64..]);

        // Unsatisfiable Range -> 416
        let (h, _) = send_raw(
            port,
            &format!(
                "GET /stream?token={}&path={} HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes=999999-\r\n\r\n",
                srv.token, enc_vid
            ),
        );
        assert!(h.starts_with("HTTP/1.1 416"), "got: {h}");
        assert!(h.contains(&format!("Content-Range: bytes */{}", payload.len())));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
