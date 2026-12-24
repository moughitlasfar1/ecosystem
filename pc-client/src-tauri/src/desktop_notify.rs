use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;

use crate::protocol::{EcosystemEvent, WireEnvelope};
use crate::transfer::TransferManager;

/// Validates that a URL uses an explicit safe web scheme (`http://` or `https://`).
pub fn is_safe_web_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.len() > 4096 || trimmed.contains('\n') || trimmed.contains('\r') {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

/// Opens a validated `http://` or `https://` URL in the OS default browser.
pub fn open_url_safe(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if !is_safe_web_url(trimmed) {
        return Err("Only http:// and https:// URLs are allowed".to_string());
    }
    #[cfg(target_os = "linux")]
    let mut cmd = {
        let mut c = Command::new("xdg-open");
        c.arg(trimmed);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = Command::new("open");
        c.arg(trimmed);
        c
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = Command::new("cmd");
        c.args(["/C", "start", "", trimmed]);
        c
    };

    cmd.spawn()
        .map_err(|e| format!("Failed to open browser: {}", e))?;
    Ok(())
}

/// Opens a local file or directory in the OS file manager / default handler.
pub fn open_path_safe(path: &PathBuf) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    let mut cmd = Command::new("xdg-open");
    #[cfg(target_os = "macos")]
    let mut cmd = Command::new("open");
    #[cfg(target_os = "windows")]
    let mut cmd = Command::new("explorer");

    cmd.arg(path)
        .spawn()
        .map_err(|e| format!("Failed to open path: {}", e))?;
    Ok(())
}

/// Formats a playback position in milliseconds into `m:ss` or `h:mm:ss`.
pub fn format_handoff_time(position_ms: u64) -> String {
    let total = position_ms / 1000;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{}:{:02}:{:02}", h, m, s)
    } else {
        format!("{}:{:02}", m, s)
    }
}

/// Rewrites supported media URLs (YouTube, youtu.be, Vimeo, Twitch VOD) to resume at `position_ms`.
/// Leaves non-media URLs and sub-second positions unchanged.
pub fn apply_handoff_timestamp(url: &str, position_ms: Option<u64>) -> String {
    let trimmed = url.trim();
    let Some(ms) = position_ms else {
        return trimmed.to_string();
    };
    if ms < 1000 || !is_safe_web_url(trimmed) {
        return trimmed.to_string();
    }
    let secs = ms / 1000;

    let (without_frag, _frag) = match trimmed.split_once('#') {
        Some((b, f)) => (b, Some(f)),
        None => (trimmed, None),
    };
    let (base, query) = match without_frag.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (without_frag, None),
    };

    let host_and_path = base
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(base);
    let (host_raw, path) = match host_and_path.split_once('/') {
        Some((h, p)) => (h, p),
        None => (host_and_path, ""),
    };
    let host = host_raw.to_ascii_lowercase();
    let path_lower = path.to_ascii_lowercase();

    let is_youtube = matches!(
        host.as_str(),
        "youtube.com"
            | "www.youtube.com"
            | "m.youtube.com"
            | "music.youtube.com"
            | "youtu.be"
    );
    if is_youtube {
        let mut params: Vec<String> = query
            .unwrap_or("")
            .split('&')
            .filter(|p| !p.is_empty())
            .filter(|p| !p.starts_with("t=") && !p.starts_with("start="))
            .map(String::from)
            .collect();
        params.push(format!("t={}", secs));
        return format!("{}?{}", base, params.join("&"));
    }

    if host == "vimeo.com" || host == "www.vimeo.com" {
        if let Some(q) = query {
            return format!("{}?{}#t={}s", base, q, secs);
        }
        return format!("{}#t={}s", base, secs);
    }

    if (host == "twitch.tv" || host == "www.twitch.tv") && path_lower.starts_with("videos/") {
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        let s = secs % 60;
        let mut params: Vec<String> = query
            .unwrap_or("")
            .split('&')
            .filter(|p| !p.is_empty())
            .filter(|p| !p.starts_with("t="))
            .map(String::from)
            .collect();
        params.push(format!("t={}h{}m{}s", h, m, s));
        return format!("{}?{}", base, params.join("&"));
    }

    trimmed.to_string()
}

/// Shows a native Linux KDE/FreeDesktop notification for a cross-device Handoff URL.
/// If `auto_open` is true, opens in the default browser immediately and shows a brief toast.
pub fn notify_handoff_url(
    title: String,
    url: String,
    auto_open: bool,
    position_ms: Option<u64>,
) {
    if !is_safe_web_url(&url) {
        return;
    }
    let final_url = apply_handoff_timestamp(&url, position_ms);
    if auto_open {
        let _ = open_url_safe(&final_url);
    }

    #[cfg(target_os = "linux")]
    std::thread::spawn(move || {
        let time_suffix = position_ms
            .filter(|ms| *ms >= 1000)
            .map(|ms| format!(" at {}", format_handoff_time(ms)))
            .unwrap_or_default();
        let summary = if title.trim().is_empty() {
            if time_suffix.is_empty() {
                "Continue from Phone".to_string()
            } else {
                format!("Continue{}", time_suffix)
            }
        } else {
            format!("Continue: {}{}", title.trim(), time_suffix)
        };
        let mut cmd = Command::new("notify-send");
        cmd.args(["-a", "Ecosystem", "-i", "web-browser", "-t", "12000"]);
        if !auto_open {
            cmd.arg("--action=open=Open in Browser");
        }
        cmd.arg(&summary).arg(&final_url);
        if let Ok(output) = cmd.output() {
            let chosen = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if chosen == "open" {
                let _ = open_url_safe(&final_url);
            }
        }
    });
}

/// Shows a native Linux KDE/FreeDesktop notification for a mirrored phone alert.
/// Clicking "Dismiss" routes a `notification_action { action: "dismiss" }` back to the phone.
pub fn notify_phone_alert(
    app_name: String,
    title: String,
    body: String,
    notification_id: String,
    device_id: String,
    outbound_tx: broadcast::Sender<String>,
) {
    #[cfg(target_os = "linux")]
    std::thread::spawn(move || {
        let app_label = format!("Ecosystem · {}", app_name);
        let summary = if title.trim().is_empty() {
            app_name.clone()
        } else {
            title
        };
        let output = Command::new("notify-send")
            .args([
                "-a",
                &app_label,
                "-i",
                "phone",
                "-t",
                "8000",
                "--action=dismiss=Dismiss on Phone",
                &summary,
                &body,
            ])
            .output();

        if let Ok(out) = output {
            let chosen = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if chosen == "dismiss" {
                let env = WireEnvelope::new(
                    device_id,
                    EcosystemEvent::NotificationAction {
                        notification_id,
                        action: "dismiss".to_string(),
                        reply_text: None,
                    },
                );
                if let Ok(json) = serde_json::to_string(&env) {
                    let _ = outbound_tx.send(json);
                }
            }
        }
    });
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (app_name, title, body, notification_id, device_id, outbound_tx);
    }
}

/// Shows a native Linux KDE/FreeDesktop notification when an encrypted file transfer finishes.
pub fn notify_file_received(filename: String, saved_path: PathBuf) {
    #[cfg(target_os = "linux")]
    std::thread::spawn(move || {
        let output = Command::new("notify-send")
            .args([
                "-a",
                "Ecosystem",
                "-i",
                "document-save",
                "-t",
                "10000",
                "--action=open=Open File",
                "--action=folder=Open Folder",
                "Encrypted File Received",
                &filename,
            ])
            .output();
        if let Ok(out) = output {
            let chosen = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if chosen == "open" {
                let _ = open_path_safe(&saved_path);
            } else if chosen == "folder" {
                if let Some(parent) = saved_path.parent() {
                    let _ = open_path_safe(&parent.to_path_buf());
                }
            }
        }
    });
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (filename, saved_path);
    }
}

/// Shows a native Linux KDE/FreeDesktop notification when a paired Phone drops below 15% battery.
pub fn notify_low_battery(device_name: String, battery_pct: u8) {
    #[cfg(target_os = "linux")]
    std::thread::spawn(move || {
        let summary = format!("Low Battery on {}", device_name);
        let body = format!("{}% remaining — plug in soon.", battery_pct);
        let _ = Command::new("notify-send")
            .args(["-a", "Ecosystem", "-i", "battery-caution", "-t", "9000", &summary, &body])
            .output();
    });
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (device_name, battery_pct);
    }
}

/// Shows a native Linux KDE/FreeDesktop notification when a Continuity Photo/Document capture arrives.
pub fn notify_camera_capture(mode: String, filename: String, saved_path: PathBuf) {
    #[cfg(target_os = "linux")]
    std::thread::spawn(move || {
        let title = if mode == "document" {
            "Document Scanned from Phone"
        } else {
            "Photo Captured from Phone"
        };
        let body = format!("{} copied to clipboard & saved to Downloads", filename);
        let output = Command::new("notify-send")
            .args([
                "-a",
                "Ecosystem",
                "-i",
                "camera-photo",
                "-t",
                "10000",
                "--action=open=Open Image",
                "--action=folder=Open Folder",
                title,
                &body,
            ])
            .output();
        if let Ok(out) = output {
            let chosen = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if chosen == "open" {
                let _ = open_path_safe(&saved_path);
            } else if chosen == "folder" {
                if let Some(parent) = saved_path.parent() {
                    let _ = open_path_safe(&parent.to_path_buf());
                }
            }
        }
    });
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (mode, filename, saved_path);
    }
}

/// Shows an on-screen Linux desktop alert while the PC microphone is live for TV Voice Search.
pub fn notify_pc_mic_recording(initiator: String) {
    #[cfg(target_os = "linux")]
    std::thread::spawn(move || {
        let body = format!("Listening via PC microphone for TV Voice Search ({})", initiator);
        let _ = Command::new("notify-send")
            .args([
                "-a",
                "Ecosystem",
                "-u",
                "normal",
                "-i",
                "audio-input-microphone",
                "-t",
                "5000",
                "PC Microphone Active",
                &body,
            ])
            .status();
    });
    #[cfg(not(target_os = "linux"))]
    {
        let _ = initiator;
    }
}

/// Alerts the user loudly on Linux when a trusted Phone/TV triggers "Find My PC".
pub fn notify_find_pc(source_label: String, message: String) {
    #[cfg(target_os = "linux")]
    std::thread::spawn(move || {
        let summary = format!("Find My PC — {}", source_label);
        let body = if message.trim().is_empty() {
            "Locate ping triggered from your Android device".to_string()
        } else {
            message
        };
        let _ = Command::new("notify-send")
            .args([
                "-a",
                "Ecosystem",
                "-u",
                "critical",
                "-i",
                "audio-volume-high",
                "-t",
                "12000",
                &summary,
                &body,
            ])
            .status();

        // Play an audible chime if canberra-gtk-play or paplay + freedesktop alarm exists
        let played = Command::new("canberra-gtk-play")
            .args(["-i", "phone-incoming-call", "-d", "Ecosystem Find My PC"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !played {
            let sound_path = "/usr/share/sounds/freedesktop/stereo/alarm-clock-elapsed.oga";
            if std::path::Path::new(sound_path).exists() {
                let _ = Command::new("paplay").arg(sound_path).status();
            }
        }
    });
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (source_label, message);
    }
}

/// Formats a transfer byte count into a human-readable string (`B`, `KB`, `MB`, `GB`).
pub fn format_transfer_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{} B", bytes)
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

/// Drops/cancels the desktop transfer approval notification helper when consent resolves or times out.
pub struct TransferPromptNotificationGuard {
    cancelled: Arc<AtomicBool>,
}

impl Drop for TransferPromptNotificationGuard {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }
}

/// Shows a critical interactive Linux desktop notification with Accept / Reject actions for an
/// incoming file offer so the user can approve or decline even while PC Hub is closed to tray.
pub fn notify_transfer_offer(
    transfer_id: String,
    peer_label: String,
    filename: String,
    size_bytes: u64,
    transfers: Arc<TransferManager>,
) -> TransferPromptNotificationGuard {
    let cancelled = Arc::new(AtomicBool::new(false));
    #[cfg(target_os = "linux")]
    {
        let cancelled_bg = Arc::clone(&cancelled);
        std::thread::spawn(move || {
            let summary = format!("Incoming File from {}", peer_label);
            let body = format!("{} ({})", filename, format_transfer_size(size_bytes));
            let Ok(mut child) = Command::new("notify-send")
                .args([
                    "-a",
                    "Ecosystem",
                    "-u",
                    "critical",
                    "-i",
                    "document-save",
                    "-t",
                    "45000",
                    "--action=accept=Accept",
                    "--action=reject=Reject",
                    &summary,
                    &body,
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
            else {
                return;
            };

            loop {
                if cancelled_bg.load(Ordering::SeqCst) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
                match child.try_wait() {
                    Ok(Some(_status)) => break,
                    Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                    Err(_) => return,
                }
            }

            let mut out_str = String::new();
            if let Some(mut stdout) = child.stdout.take() {
                let _ = stdout.read_to_string(&mut out_str);
            }
            match out_str.trim() {
                "accept" => {
                    transfers.resolve_consent(&transfer_id, true);
                }
                "reject" => {
                    transfers.resolve_consent(&transfer_id, false);
                }
                _ => {}
            }
        });
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (transfer_id, peer_label, filename, size_bytes, transfers);
    }
    TransferPromptNotificationGuard { cancelled }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_validation_allows_only_http_and_https() {
        assert!(is_safe_web_url("https://example.com/path?a=1"));
        assert!(is_safe_web_url("http://192.168.1.6:8080/test"));
        assert!(!is_safe_web_url("file:///etc/passwd"));
        assert!(!is_safe_web_url("javascript:alert(1)"));
        assert!(!is_safe_web_url("https://evil.com\nrm -rf /"));
        assert!(!is_safe_web_url(""));
    }

    #[test]
    fn format_transfer_size_human_readable() {
        assert_eq!(format_transfer_size(512), "512 B");
        assert_eq!(format_transfer_size(2048), "2.0 KB");
        assert_eq!(format_transfer_size(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(format_transfer_size(2 * 1024 * 1024 * 1024), "2.00 GB");
    }

    #[test]
    fn apply_handoff_timestamp_rewrites_media_urls_only() {
        assert_eq!(
            apply_handoff_timestamp("https://www.youtube.com/watch?v=abc123&t=10", Some(125_000)),
            "https://www.youtube.com/watch?v=abc123&t=125"
        );
        assert_eq!(
            apply_handoff_timestamp("https://youtu.be/abc123", Some(62_500)),
            "https://youtu.be/abc123?t=62"
        );
        assert_eq!(
            apply_handoff_timestamp("https://vimeo.com/123456", Some(45_000)),
            "https://vimeo.com/123456#t=45s"
        );
        assert_eq!(
            apply_handoff_timestamp("https://www.twitch.tv/videos/98765", Some(3_665_000)),
            "https://www.twitch.tv/videos/98765?t=1h1m5s"
        );
        assert_eq!(
            apply_handoff_timestamp("https://example.com/article", Some(90_000)),
            "https://example.com/article"
        );
        assert_eq!(
            apply_handoff_timestamp("https://youtu.be/abc123", Some(500)),
            "https://youtu.be/abc123"
        );
        assert_eq!(format_handoff_time(125_000), "2:05");
        assert_eq!(format_handoff_time(3_665_000), "1:01:05");
    }
}
