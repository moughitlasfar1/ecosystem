use serde::Serialize;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::{broadcast, mpsc};

use crate::protocol::{EcosystemEvent, WireEnvelope};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MediaStateInfo {
    pub player: String,
    pub status: String,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub volume: Option<f32>,
    pub muted: Option<bool>,
    pub position_ms: Option<u64>,
    pub duration_ms: Option<u64>,
    pub can_seek: Option<bool>,
    pub url: Option<String>,
    pub can_next: bool,
    pub can_prev: bool,
}

/// Parses `pactl get-sink-volume @DEFAULT_SINK@` stdout into a scalar volume (`0.0..=1.5`).
pub fn parse_pactl_volume_output(text: &str) -> Option<f32> {
    // Example: "Volume: front-left: 42598 /  65% / -11.22 dB, ..."
    for tok in text.split_whitespace() {
        if let Some(pct_str) = tok.strip_suffix('%') {
            if let Ok(pct) = pct_str.parse::<f32>() {
                return Some((pct / 100.0).clamp(0.0, 1.5));
            }
        }
    }
    None
}

/// Parses `pactl get-sink-mute @DEFAULT_SINK@` stdout (`Mute: yes` / `Mute: no`).
pub fn parse_pactl_mute_output(text: &str) -> Option<bool> {
    let lower = text.trim().to_ascii_lowercase();
    if lower.contains("yes") {
        Some(true)
    } else if lower.contains("no") {
        Some(false)
    } else {
        None
    }
}

/// Returns true only for `pactl subscribe` sink change events (e.g. `Event 'change' on sink #54`),
/// ignoring `sink-input` or unrelated client events.
pub fn is_pactl_sink_change_event(line: &str) -> bool {
    let trimmed = line.trim();
    let has_change = trimmed.contains("'change'") || trimmed.contains(" change ");
    if !has_change {
        return false;
    }
    trimmed.contains(" on sink #")
        || trimmed.ends_with(" on sink")
        || trimmed.contains(" on sink ")
}

/// Queries the default audio output volume as a `0.0..=1.0` float (`0.0..=1.5` before clamp).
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
        return parse_pactl_volume_output(&String::from_utf8_lossy(&out.stdout));
    }
    #[cfg(target_os = "windows")]
    {
        return crate::windows_bridge::query_master_volume();
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        None
    }
}

/// Queries whether the default audio output sink is muted.
pub fn query_sink_muted() -> Option<bool> {
    #[cfg(target_os = "linux")]
    {
        let out = Command::new("pactl")
            .args(["get-sink-mute", "@DEFAULT_SINK@"])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        return parse_pactl_mute_output(&String::from_utf8_lossy(&out.stdout));
    }
    #[cfg(target_os = "windows")]
    {
        return crate::windows_bridge::query_master_mute();
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        None
    }
}

/// Queries the active MPRIS2 media player via `playerctl` (or Windows SMTC),
/// plus default sink volume/mute state.
pub fn query_current_media() -> Option<MediaStateInfo> {
    #[cfg(target_os = "linux")]
    {
        let volume = query_sink_volume().map(|v| v.clamp(0.0, 1.0));
        let muted = query_sink_muted();

        if let Some(status_out) = Command::new("playerctl").arg("status").output().ok() {
            if status_out.status.success() {
                let raw_status = String::from_utf8_lossy(&status_out.stdout)
                    .trim()
                    .to_ascii_lowercase();
                let status = match raw_status.as_str() {
                    "playing" => "playing",
                    "paused" => "paused",
                    _ => "stopped",
                }
                .to_string();

                if let Ok(meta_out) = Command::new("playerctl")
                    .args([
                        "metadata",
                        "--format",
                        "{{playerName}}\t{{title}}\t{{artist}}\t{{album}}\t{{mpris:length}}\t{{xesam:url}}",
                    ])
                    .output()
                {
                    if meta_out.status.success() {
                        let line = String::from_utf8_lossy(&meta_out.stdout);
                        let parts: Vec<&str> = line.trim_end_matches('\n').split('\t').collect();
                        let player = parts.first().copied().unwrap_or("Media").trim().to_string();
                        let title = parts.get(1).copied().unwrap_or("").trim().to_string();
                        if !title.is_empty() || status != "stopped" {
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
                            let duration_ms = parts
                                .get(4)
                                .and_then(|s| s.trim().parse::<u64>().ok())
                                .filter(|us| *us > 0)
                                .map(|us| us / 1000);
                            let url = parts
                                .get(5)
                                .map(|s| s.trim())
                                .filter(|s| !s.is_empty())
                                .map(String::from);
                            let position_ms = Command::new("playerctl")
                                .arg("position")
                                .output()
                                .ok()
                                .filter(|o| o.status.success())
                                .and_then(|o| {
                                    String::from_utf8_lossy(&o.stdout)
                                        .trim()
                                        .parse::<f64>()
                                        .ok()
                                })
                                .filter(|s| s.is_finite() && *s >= 0.0)
                                .map(|s| (s * 1000.0).round() as u64);
                            let can_seek = Some(duration_ms.map(|d| d > 0).unwrap_or(false));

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
                                muted,
                                position_ms,
                                duration_ms,
                                can_seek,
                                url,
                                can_next: true,
                                can_prev: true,
                            });
                        }
                    }
                }
            }
        }

        return volume.map(|vol| MediaStateInfo {
            player: "System Audio".to_string(),
            status: "stopped".to_string(),
            title: String::new(),
            artist: None,
            album: None,
            volume: Some(vol),
            muted,
            position_ms: None,
            duration_ms: None,
            can_seek: Some(false),
            url: None,
            can_next: false,
            can_prev: false,
        });
    }
    #[cfg(target_os = "windows")]
    {
        return crate::windows_bridge::query_current_media();
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        None
    }
}

/// Executes a bidirectional MPRIS2 / PipeWire (Linux) or SMTC / CoreAudio (Windows) media control command.
pub fn handle_media_control(
    action: &str,
    volume: Option<f32>,
    position_ms: Option<u64>,
) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        match action {
            "play_pause" => run_cmd("playerctl", &["play-pause"]),
            "play" => run_cmd("playerctl", &["play"]),
            "pause" => run_cmd("playerctl", &["pause"]),
            "next" => run_cmd("playerctl", &["next"]),
            "previous" => run_cmd("playerctl", &["previous"]),
            "stop" => run_cmd("playerctl", &["stop"]),
            "rewind" => run_cmd("playerctl", &["position", "10-"]),
            "fast_forward" => run_cmd("playerctl", &["position", "10+"]),
            "seek" => {
                let ms = position_ms.ok_or_else(|| "Missing position_ms for seek".to_string())?;
                let secs = (ms as f64) / 1000.0;
                let arg = format!("{:.2}", secs);
                run_cmd("playerctl", &["position", &arg])
            }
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
    #[cfg(target_os = "windows")]
    {
        return crate::windows_bridge::handle_media_control(action, volume, position_ms);
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = (action, volume, position_ms);
        Err("Media control is only implemented on Linux and Windows".to_string())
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

fn media_sig_equal(a: &Option<MediaStateInfo>, b: &Option<MediaStateInfo>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => {
            x.player == y.player
                && x.status == y.status
                && x.title == y.title
                && x.artist == y.artist
                && x.album == y.album
                && x.volume == y.volume
                && x.muted == y.muted
                && x.duration_ms == y.duration_ms
                && x.can_seek == y.can_seek
                && x.can_next == y.can_next
                && x.can_prev == y.can_prev
                && x.position_ms.map(|ms| ms / 3000) == y.position_ms.map(|ms| ms / 3000)
        }
        _ => false,
    }
}

fn broadcast_media_state(
    device_id: &str,
    current_media: &Arc<Mutex<Option<MediaStateInfo>>>,
    last_state: &mut Option<MediaStateInfo>,
    outbound_tx: &broadcast::Sender<String>,
    queried: Option<MediaStateInfo>,
) {
    if let Ok(mut guard) = current_media.lock() {
        *guard = queried.clone();
    }
    if media_sig_equal(&queried, last_state) {
        return;
    }
    *last_state = queried.clone();

    let Some(info) = queried else {
        return;
    };

    let envelope = WireEnvelope::new(
        device_id.to_string(),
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
            position_ms: info.position_ms,
            duration_ms: info.duration_ms,
            can_seek: info.can_seek,
            url: info.url,
            muted: info.muted,
        },
    );
    if let Ok(serialized) = serde_json::to_string(&envelope) {
        let _ = outbound_tx.send(serialized);
    }
}

/// Event-driven PipeWire + MPRIS2 watcher on Linux (`pactl subscribe` + `playerctl --follow`),
/// replacing the legacy `pactl get-sink-volume` polling loop.
pub async fn start_mpris_watcher(
    device_id: String,
    current_media: Arc<Mutex<Option<MediaStateInfo>>>,
    outbound_tx: broadcast::Sender<String>,
) {
    #[cfg(target_os = "linux")]
    {
        let (event_tx, mut event_rx) = mpsc::unbounded_channel::<()>();

        // 1) Asynchronous `pactl subscribe` PipeWire/PulseAudio sink event listener.
        let pactl_tx = event_tx.clone();
        tokio::spawn(async move {
            loop {
                let child = tokio::process::Command::new("pactl")
                    .arg("subscribe")
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .kill_on_drop(true)
                    .spawn();

                match child {
                    Ok(mut proc) => {
                        if let Some(stdout) = proc.stdout.take() {
                            let mut lines = BufReader::new(stdout).lines();
                            while let Ok(Some(line)) = lines.next_line().await {
                                if is_pactl_sink_change_event(&line) {
                                    let _ = pactl_tx.send(());
                                }
                            }
                        }
                        let _ = proc.wait().await;
                    }
                    Err(_) => {
                        tokio::time::sleep(Duration::from_secs(5)).await;
                        continue;
                    }
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        });

        // 2) Asynchronous `playerctl --follow` MPRIS2 track & playback listener.
        let playerctl_tx = event_tx.clone();
        tokio::spawn(async move {
            loop {
                let child = tokio::process::Command::new("playerctl")
                    .args([
                        "--follow",
                        "metadata",
                        "--format",
                        "{{status}}\t{{playerName}}\t{{title}}\t{{artist}}\t{{album}}",
                    ])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .kill_on_drop(true)
                    .spawn();

                match child {
                    Ok(mut proc) => {
                        if let Some(stdout) = proc.stdout.take() {
                            let mut lines = BufReader::new(stdout).lines();
                            while let Ok(Some(_)) = lines.next_line().await {
                                let _ = playerctl_tx.send(());
                            }
                        }
                        let _ = proc.wait().await;
                    }
                    Err(_) => {
                        tokio::time::sleep(Duration::from_secs(10)).await;
                        continue;
                    }
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        });

        let mut last_state: Option<MediaStateInfo> = None;
        let initial = tokio::task::spawn_blocking(query_current_media)
            .await
            .ok()
            .flatten();
        broadcast_media_state(
            &device_id,
            &current_media,
            &mut last_state,
            &outbound_tx,
            initial,
        );

        while event_rx.recv().await.is_some() {
            // Coalesce rapid consecutive sink/MPRIS events within a short window.
            tokio::time::sleep(Duration::from_millis(25)).await;
            while event_rx.try_recv().is_ok() {}

            let queried = tokio::task::spawn_blocking(query_current_media)
                .await
                .ok()
                .flatten();
            broadcast_media_state(
                &device_id,
                &current_media,
                &mut last_state,
                &outbound_tx,
                queried,
            );
        }
        return;
    }

    #[cfg(target_os = "windows")]
    {
        crate::windows_bridge::start_windows_media_watcher(
            device_id,
            current_media,
            outbound_tx,
        )
        .await;
        return;
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = (device_id, current_media, outbound_tx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pactl_volume_and_mute_outputs() {
        let vol_out = "Volume: front-left: 42598 /  65% / -11.22 dB,   front-right: 42598 /  65% / -11.22 dB";
        let v = parse_pactl_volume_output(vol_out).unwrap();
        assert!((v - 0.65).abs() < 0.001);

        assert_eq!(parse_pactl_mute_output("Mute: yes\n"), Some(true));
        assert_eq!(parse_pactl_mute_output("Mute: no\n"), Some(false));
        assert_eq!(parse_pactl_mute_output(""), None);
    }

    #[test]
    fn detects_only_sink_change_events_from_pactl_subscribe() {
        assert!(is_pactl_sink_change_event("Event 'change' on sink #54"));
        assert!(is_pactl_sink_change_event("Event 'change' on sink #0"));
        assert!(!is_pactl_sink_change_event("Event 'change' on sink-input #91"));
        assert!(!is_pactl_sink_change_event("Event 'new' on sink #54"));
        assert!(!is_pactl_sink_change_event("Event 'remove' on client #12"));
    }
}
