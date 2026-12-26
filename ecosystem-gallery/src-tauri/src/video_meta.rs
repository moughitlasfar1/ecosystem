use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoMetadata {
    pub path: String,
    pub duration_secs: Option<f64>,
    pub width: u32,
    pub height: u32,
    pub codec: Option<String>,
}

/// Probes video dimensions, codec, and duration lazily via `ffprobe`.
/// Never called during full-library scans so folder indexing remains instant.
pub fn probe_video_file(path: &Path) -> Result<VideoMetadata, String> {
    if !path.is_file() {
        return Err(format!("Video file not found: {}", path.display()));
    }
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,codec_name:format=duration",
            "-of",
            "json",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "ffprobe is not installed (install ffmpeg).".to_string()
            } else {
                format!("Failed to run ffprobe: {}", e)
            }
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("ffprobe failed: {}", stderr.trim()));
    }

    let val: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("Invalid ffprobe JSON: {}", e))?;

    let stream = val
        .get("streams")
        .and_then(|s| s.as_array())
        .and_then(|arr| arr.first());

    let width = stream
        .and_then(|s| s.get("width"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as u32;
    let height = stream
        .and_then(|s| s.get("height"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as u32;
    let codec = stream
        .and_then(|s| s.get("codec_name"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let duration_secs = val
        .get("format")
        .and_then(|f| f.get("duration"))
        .and_then(|v| {
            v.as_f64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
        })
        .filter(|d| d.is_finite() && *d >= 0.0);

    Ok(VideoMetadata {
        path: path.to_string_lossy().to_string(),
        duration_secs,
        width,
        height,
        codec,
    })
}

/// Launches the media file detached in the user's preferred external player (`mpv`, `vlc`, or `xdg-open`).
pub fn launch_external_player(path: &Path, preferred: &str) -> Result<String, String> {
    if !path.is_file() {
        return Err(format!("File not found: {}", path.display()));
    }

    let mut cmd = match preferred {
        "mpv" => {
            let mut c = Command::new("mpv");
            c.args(["--force-window=yes", "--"]).arg(path);
            c
        }
        "vlc" => {
            let mut c = Command::new("vlc");
            c.arg("--").arg(path);
            c
        }
        _ => {
            let mut c = Command::new("xdg-open");
            c.arg(path);
            c
        }
    };

    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    match cmd.spawn() {
        Ok(_) => Ok(match preferred {
            "mpv" => "Opened in mpv".to_string(),
            "vlc" => "Opened in VLC".to_string(),
            _ => "Opened with system player".to_string(),
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let msg = match preferred {
                "mpv" => "mpv is not installed. Install with: sudo pacman -S --needed mpv",
                "vlc" => "vlc is not installed. Install with: sudo pacman -S --needed vlc",
                _ => "xdg-open is not available on this system.",
            };
            Err(msg.to_string())
        }
        Err(e) => Err(format!("Failed to launch external player: {}", e)),
    }
}
