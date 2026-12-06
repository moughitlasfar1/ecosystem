use serde::Serialize;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast;

use crate::protocol::{EcosystemEvent, WireEnvelope};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MediaStateInfo {
    pub player: String,
    pub status: String,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub volume: Option<f32>,
    pub can_next: bool,
    pub can_prev: bool,
}

/// Queries the default PipeWire/PulseAudio sink volume as a 0.0..=1.0 float.
pub fn query_sink_volume() -> Option<f32> {
    #[cfg(target_os = "linux")]
    {
        let out = Command::new("pactl")
            .args(["get-sink-volume", "@DEFAULT_SINK@"])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        // Example: "Volume: front-left: 42598 /  65% / -11.22 dB, ..."
        for tok in text.split_whitespace() {
            if let Some(pct_str) = tok.strip_suffix('%') {
                if let Ok(pct) = pct_str.parse::<f32>() {
                    return Some((pct / 100.0).clamp(0.0, 1.5));
                }
            }
        }
    }
    None
}

/// Queries the active MPRIS2 media player via `playerctl`.
pub fn query_current_media() -> Option<MediaStateInfo> {
    #[cfg(target_os = "linux")]
    {
        let status_out = Command::new("playerctl").arg("status").output().ok()?;
        if !status_out.status.success() {
            return None;
        }
        let raw_status = String::from_utf8_lossy(&status_out.stdout)
            .trim()
            .to_ascii_lowercase();
        let status = match raw_status.as_str() {
            "playing" => "playing",
            "paused" => "paused",
            _ => "stopped",
        }
        .to_string();

        let meta_out = Command::new("playerctl")
            .args([
                "metadata",
                "--format",
                "{{playerName}}\t{{title}}\t{{artist}}\t{{album}}",
            ])
            .output()
            .ok()?;
        if !meta_out.status.success() {
            return None;
        }
        let line = String::from_utf8_lossy(&meta_out.stdout);
        let parts: Vec<&str> = line.trim_end_matches('\n').split('\t').collect();
        let player = parts.first().copied().unwrap_or("Media").trim().to_string();
        let title = parts.get(1).copied().unwrap_or("").trim().to_string();
        if title.is_empty() && status == "stopped" {
            return None;
        }
        let artist = parts
            .get(2)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(String::from);
        let album = parts
            .get(3)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(String::from);

        let volume = query_sink_volume().map(|v| v.clamp(0.0, 1.0));

        return Some(MediaStateInfo {
            player: if player.is_empty() {
                "Media".to_string()
            } else {
                player
            },
            status,
            title: if title.is_empty() {
                "Unknown track".to_string()
            } else {
                title
            },
            artist,
            album,
            volume,
            can_next: true,
            can_prev: true,
        });
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Executes a bidirectional MPRIS2 / PipeWire media control command.
pub fn handle_media_control(action: &str, volume: Option<f32>) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        match action {
            "play_pause" => run_cmd("playerctl", &["play-pause"]),
            "play" => run_cmd("playerctl", &["play"]),
            "pause" => run_cmd("playerctl", &["pause"]),
            "next" => run_cmd("playerctl", &["next"]),
            "previous" => run_cmd("playerctl", &["previous"]),
            "stop" => run_cmd("playerctl", &["stop"]),
            "volume_up" => run_cmd("pactl", &["set-sink-volume", "@DEFAULT_SINK@", "+5%"]),
            "volume_down" => run_cmd("pactl", &["set-sink-volume", "@DEFAULT_SINK@", "-5%"]),
            "volume_mute" => run_cmd("pactl", &["set-sink-mute", "@DEFAULT_SINK@", "toggle"]),
            "set_volume" => {
                let pct = ((volume.unwrap_or(0.5).clamp(0.0, 1.0)) * 100.0).round() as u32;
                let arg = format!("{}%", pct);
                run_cmd("pactl", &["set-sink-volume", "@DEFAULT_SINK@", &arg])
            }
            other => Err(format!("Unsupported media_control action: {}", other)),
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (action, volume);
        Err("MPRIS2 media control is only implemented on Linux".to_string())
    }
}

#[cfg(target_os = "linux")]
fn run_cmd(bin: &str, args: &[&str]) -> Result<(), String> {
    let status = Command::new(bin)
        .args(args)
        .status()
        .map_err(|e| format!("Failed to invoke {}: {}", bin, e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{} {:?} exited with {}", bin, args, status))
    }
}

/// Background MPRIS2 poller that broadcasts `media_state` to authenticated peers on change.
pub async fn start_mpris_watcher(
    device_id: String,
    current_media: Arc<Mutex<Option<MediaStateInfo>>>,
    outbound_tx: broadcast::Sender<String>,
) {
    let mut last_state: Option<MediaStateInfo> = None;
    let mut interval = tokio::time::interval(Duration::from_millis(1500));

    loop {
        interval.tick().await;
        let queried = tokio::task::spawn_blocking(query_current_media)
            .await
            .ok()
            .flatten();

        if queried == last_state {
            continue;
        }
        last_state = queried.clone();

        if let Ok(mut guard) = current_media.lock() {
            *guard = queried.clone();
        }

        let Some(info) = queried else {
            continue;
        };

        let envelope = WireEnvelope::new(
            device_id.clone(),
            EcosystemEvent::MediaState {
                player: info.player,
                status: info.status,
                title: info.title,
                artist: info.artist,
                album: info.album,
                volume: info.volume,
                can_next: Some(info.can_next),
                can_prev: Some(info.can_prev),
                target: Some("pc".to_string()),
                package_name: None,
                position_ms: None,
                muted: None,
            },
        );
        if let Ok(serialized) = serde_json::to_string(&envelope) {
            let _ = outbound_tx.send(serialized);
        }
    }
}
