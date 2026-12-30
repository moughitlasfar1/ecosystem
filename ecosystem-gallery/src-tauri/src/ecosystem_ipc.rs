use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tauri::{Emitter, Manager};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader as TokioBufReader};
use tokio::net::UnixListener;

use crate::config::{gallery_socket_path, pc_ipc_socket_path};
use crate::google_photos::GooglePhotosManager;

pub const MAX_IPC_LINE_BYTES: usize = 64 * 1024;
pub const IPC_IO_TIMEOUT: Duration = Duration::from_secs(5);

/// Reads a single newline-delimited IPC message capped at `max_bytes` with a timeout,
/// preventing malformed or stalled local clients from exhausting memory or holding tasks open.
pub async fn read_bounded_ipc_line<R>(
    reader: R,
    max_bytes: usize,
    timeout: Duration,
) -> Result<String, &'static str>
where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut limited = TokioBufReader::new(reader.take((max_bytes + 1) as u64));
    let mut line = String::new();
    match tokio::time::timeout(timeout, limited.read_line(&mut line)).await {
        Err(_) => Err("timeout"),
        Ok(Err(_)) => Err("read_error"),
        Ok(Ok(0)) => Err("eof"),
        Ok(Ok(_)) => {
            if line.len() > max_bytes {
                Err("line_too_large")
            } else {
                Ok(line)
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PcThemeState {
    pub seed: u32,
    pub mode: String,
    pub use_dynamic_color: Option<bool>,
    pub preset_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EcosystemStatus {
    pub gallery_socket_path: String,
    pub gallery_socket_active: bool,
    pub pc_hub_socket_path: String,
    pub pc_hub_connected: bool,
}

pub fn check_ecosystem_status() -> EcosystemStatus {
    let gal_sock = gallery_socket_path();
    let gal_active = gal_sock.exists() && UnixStream::connect(&gal_sock).is_ok();
    let pc_sock = pc_ipc_socket_path();
    let pc_connected = pc_sock.exists() && UnixStream::connect(&pc_sock).is_ok();
    EcosystemStatus {
        gallery_socket_path: gal_sock.to_string_lossy().to_string(),
        gallery_socket_active: gal_active,
        pc_hub_socket_path: pc_sock.to_string_lossy().to_string(),
        pc_hub_connected: pc_connected,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GalleryIpcRequest {
    Ping,
    GetUploadStatus,
    PauseUpload,
    ResumeUpload,
    RefreshRecents,
    OpenPixelTab,
    SetTheme(String),
}

pub fn parse_gallery_ipc_request(line: &str) -> Option<GalleryIpcRequest> {
    let trimmed = line.trim();
    if trimmed == "ping" {
        return Some(GalleryIpcRequest::Ping);
    }
    if trimmed == "get_upload_status" {
        return Some(GalleryIpcRequest::GetUploadStatus);
    }
    if trimmed == "pause_upload" {
        return Some(GalleryIpcRequest::PauseUpload);
    }
    if trimmed == "resume_upload" {
        return Some(GalleryIpcRequest::ResumeUpload);
    }
    if trimmed == "refresh_recents" {
        return Some(GalleryIpcRequest::RefreshRecents);
    }
    if trimmed == "open_pixel_tab" {
        return Some(GalleryIpcRequest::OpenPixelTab);
    }
    if let Some(json) = trimmed.strip_prefix("set_theme:") {
        return Some(GalleryIpcRequest::SetTheme(json.trim().to_string()));
    }
    None
}

/// Starts the `0600` Unix Domain Socket server at `/run/user/$UID/ecosystem-gallery.sock`
/// so `pc-client` can query upload status, pause/resume uploads, or push theme updates.
pub fn start_gallery_ipc_server(
    app: tauri::AppHandle,
    uploader: Arc<GooglePhotosManager>,
) {
    tauri::async_runtime::spawn(async move {
        let path = gallery_socket_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::remove_file(&path);

        let listener = match UnixListener::bind(&path) {
            Ok(l) => l,
            Err(err) => {
                eprintln!("[Gallery][IPC] Failed to bind {:?}: {}", path, err);
                return;
            }
        };
        if let Ok(meta) = std::fs::metadata(&path) {
            let mut perms = meta.permissions();
            perms.set_mode(0o600);
            let _ = std::fs::set_permissions(&path, perms);
        }
        println!("[Gallery][IPC] Listening at {:?}", path);

        loop {
            let Ok((stream, _)) = listener.accept().await else {
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            };
            let app_clone = app.clone();
            let uploader_clone = Arc::clone(&uploader);
            tauri::async_runtime::spawn(async move {
                let (reader_half, mut writer_half) = stream.into_split();
                let line = match read_bounded_ipc_line(
                    reader_half,
                    MAX_IPC_LINE_BYTES,
                    IPC_IO_TIMEOUT,
                )
                .await
                {
                    Ok(l) => l,
                    Err("line_too_large") => {
                        let _ = tokio::time::timeout(
                            IPC_IO_TIMEOUT,
                            writer_half.write_all(b"{\"ok\":false,\"error\":\"line_too_large\"}\n"),
                        )
                        .await;
                        let _ = tokio::time::timeout(IPC_IO_TIMEOUT, writer_half.flush()).await;
                        return;
                    }
                    Err(_) => return,
                };
                let reply = match parse_gallery_ipc_request(&line) {
                    Some(GalleryIpcRequest::Ping) => r#"{"ok":true,"app":"ecosystem-gallery"}"#.to_string(),
                    Some(GalleryIpcRequest::GetUploadStatus) => {
                        serde_json::to_string(&uploader_clone.status())
                            .unwrap_or_else(|_| r#"{"ok":false}"#.to_string())
                    }
                    Some(GalleryIpcRequest::PauseUpload) => {
                        uploader_clone.set_paused(true);
                        let _ = app_clone.emit("gallery:upload-status", uploader_clone.status());
                        serde_json::to_string(&uploader_clone.status())
                            .unwrap_or_else(|_| r#"{"ok":true}"#.to_string())
                    }
                    Some(GalleryIpcRequest::ResumeUpload) => {
                        uploader_clone.set_paused(false);
                        let _ = app_clone.emit("gallery:upload-status", uploader_clone.status());
                        serde_json::to_string(&uploader_clone.status())
                            .unwrap_or_else(|_| r#"{"ok":true}"#.to_string())
                    }
                    Some(GalleryIpcRequest::RefreshRecents) => {
                        let _ = app_clone.emit("gallery:recents-updated", true);
                        r#"{"ok":true}"#.to_string()
                    }
                    Some(GalleryIpcRequest::OpenPixelTab) => {
                        if let Some(win) = app_clone.get_webview_window("main") {
                            let _ = win.unminimize();
                            let _ = win.show();
                            let _ = win.set_focus();
                        }
                        let _ = app_clone.emit("gallery:open-pixel-tab", true);
                        r#"{"ok":true}"#.to_string()
                    }
                    Some(GalleryIpcRequest::SetTheme(json)) => {
                        let _ = app_clone.emit("gallery:theme-sync", json);
                        r#"{"ok":true}"#.to_string()
                    }
                    None => r#"{"ok":false,"error":"unknown_command"}"#.to_string(),
                };
                let _ = tokio::time::timeout(IPC_IO_TIMEOUT, writer_half.write_all(reply.as_bytes())).await;
                let _ = tokio::time::timeout(IPC_IO_TIMEOUT, writer_half.write_all(b"\n")).await;
                let _ = tokio::time::timeout(IPC_IO_TIMEOUT, writer_half.flush()).await;
            });
        }
    });
}

fn send_pc_ipc_command(cmd: &str) -> Result<String, String> {
    send_pc_ipc_command_with_timeout(cmd, Duration::from_secs(3))
}

fn send_pc_ipc_command_with_timeout(cmd: &str, read_timeout: Duration) -> Result<String, String> {
    let sock: PathBuf = pc_ipc_socket_path();
    if !sock.exists() {
        return Err("Ecosystem PC Hub is not running.".to_string());
    }
    let mut stream = UnixStream::connect(&sock)
        .map_err(|e| format!("Cannot connect to PC Hub IPC ({}): {}", sock.display(), e))?;
    let _ = stream.set_read_timeout(Some(read_timeout));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    stream
        .write_all(format!("{}\n", cmd).as_bytes())
        .map_err(|e| format!("IPC write failed: {}", e))?;
    stream.flush().map_err(|e| format!("IPC flush failed: {}", e))?;
    let mut reader = BufReader::new(stream);
    let mut reply = String::new();
    reader
        .read_line(&mut reply)
        .map_err(|e| format!("IPC read failed: {}", e))?;
    Ok(reply.trim().to_string())
}

pub fn parse_pc_ipc_cast_reply(reply: &str) -> Result<String, String> {
    let trimmed = reply.trim();
    if trimmed.is_empty() {
        return Err("Ecosystem PC Hub returned an empty response.".to_string());
    }
    if let Some(err) = trimmed.strip_prefix("error:") {
        let msg = err.trim();
        return Err(if msg.is_empty() {
            "Ecosystem PC Hub failed to cast to TV.".to_string()
        } else {
            msg.to_string()
        });
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Ok(trimmed.to_string());
    }
    Err(format!("Unexpected PC Hub cast reply: {}", trimmed))
}

pub fn check_tv_connected_via_pc_hub() -> Result<bool, String> {
    let raw = send_pc_ipc_command("tv_status")?;
    if raw == "ok" || raw.is_empty() {
        return Err(
            "Running Ecosystem PC Hub is outdated and cannot confirm TV connection. Rebuild/restart ecosystem-pc and open the Ecosystem app on your TV."
                .to_string(),
        );
    }
    if let Some(err) = raw.strip_prefix("error:") {
        return Err(err.trim().to_string());
    }
    let val: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|_| format!("Unexpected TV status reply from PC Hub: {}", raw))?;
    Ok(val
        .get("tv_connected")
        .and_then(|v| v.as_bool())
        .unwrap_or(false))
}

pub fn cast_image_via_pc_hub(path: &str) -> Result<String, String> {
    // Quick protocol check so legacy PC Hub binaries fail loudly, while letting
    // `cast_image:` wake and auto-pair the TV via ADB even when `tv_connected` is false.
    let _ = check_tv_connected_via_pc_hub()?;
    let reply = send_pc_ipc_command_with_timeout(
        &format!("cast_image:{}", path),
        Duration::from_secs(10),
    )?;
    parse_pc_ipc_cast_reply(&reply)
}

pub fn copy_image_via_pc_hub(path: &str) -> Result<String, String> {
    let reply = send_pc_ipc_command(&format!("copy_image:{}", path))?;
    if let Some(err) = reply.strip_prefix("error:") {
        return Err(err.trim().to_string());
    }
    Ok(reply)
}

pub fn stop_tv_cast_via_pc_hub() -> Result<String, String> {
    let reply = send_pc_ipc_command("cast_stop")?;
    if let Some(err) = reply.strip_prefix("error:") {
        return Err(err.trim().to_string());
    }
    Ok(reply)
}

pub fn fetch_theme_from_pc_hub() -> Option<PcThemeState> {
    let raw = send_pc_ipc_command("get_theme").ok()?;
    if raw.is_empty() || raw == "null" || raw == "ok" {
        return None;
    }
    serde_json::from_str::<PcThemeState>(&raw).ok()
}

pub fn fetch_pixel_media_endpoint() -> Option<crate::pixel_media::PixelEndpoint> {
    let raw = send_pc_ipc_command_with_timeout(
        "get_pixel_media_endpoint",
        Duration::from_secs(5),
    )
    .ok()?;
    if raw.is_empty() || raw == "null" || raw == "ok" {
        return None;
    }
    serde_json::from_str::<crate::pixel_media::PixelEndpoint>(&raw).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gallery_ipc_commands() {
        assert_eq!(parse_gallery_ipc_request("ping\n"), Some(GalleryIpcRequest::Ping));
        assert_eq!(
            parse_gallery_ipc_request("get_upload_status"),
            Some(GalleryIpcRequest::GetUploadStatus)
        );
        assert_eq!(
            parse_gallery_ipc_request("pause_upload"),
            Some(GalleryIpcRequest::PauseUpload)
        );
        assert_eq!(
            parse_gallery_ipc_request("resume_upload"),
            Some(GalleryIpcRequest::ResumeUpload)
        );
        assert_eq!(
            parse_gallery_ipc_request("set_theme:{\"mode\":\"dark\"}"),
            Some(GalleryIpcRequest::SetTheme("{\"mode\":\"dark\"}".to_string()))
        );
        assert_eq!(parse_gallery_ipc_request("bogus"), None);
    }

    #[test]
    fn parses_pc_hub_cast_replies_loudly() {
        assert_eq!(
            parse_pc_ipc_cast_reply("http://192.168.1.10:8901/media/tok"),
            Ok("http://192.168.1.10:8901/media/tok".to_string())
        );
        assert!(parse_pc_ipc_cast_reply("error: No Android TV connected").is_err());
        assert!(parse_pc_ipc_cast_reply("").is_err());
        assert!(parse_pc_ipc_cast_reply("ok").is_err());
    }

    #[tokio::test]
    async fn bounded_ipc_reader_accepts_normal_rejects_oversized_and_times_out() {
        let ok = read_bounded_ipc_line(
            &b"ping\n"[..],
            MAX_IPC_LINE_BYTES,
            Duration::from_secs(1),
        )
        .await;
        assert_eq!(ok, Ok("ping\n".to_string()));

        let big = vec![b'a'; MAX_IPC_LINE_BYTES + 128];
        let err = read_bounded_ipc_line(
            big.as_slice(),
            MAX_IPC_LINE_BYTES,
            Duration::from_secs(1),
        )
        .await;
        assert_eq!(err, Err("line_too_large"));

        let (mut _writer, reader) = tokio::io::duplex(64);
        let timed_out = read_bounded_ipc_line(
            reader,
            MAX_IPC_LINE_BYTES,
            Duration::from_millis(80),
        )
        .await;
        assert_eq!(timed_out, Err("timeout"));
    }
}
