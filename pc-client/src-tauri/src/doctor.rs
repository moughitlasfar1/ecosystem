use serde::Serialize;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::screen_bridge::detect_h264_encoder;

#[derive(Debug, Clone, Serialize)]
pub struct DoctorCheck {
    pub id: String,
    pub name: String,
    pub category: String,
    pub status: String, // "ok" | "warn" | "missing"
    pub detail: String,
    pub fix_command: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DoctorReport {
    pub healthy_count: usize,
    pub total_count: usize,
    pub checks: Vec<DoctorCheck>,
}

fn has_bin(name: &str) -> bool {
    Command::new("which")
        .arg(name)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn has_gst_element(name: &str) -> bool {
    Command::new("gst-inspect-1.0")
        .arg(name)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn run_diagnostics(keyring_backend: &str, display_backend: &str) -> DoctorReport {
    let mut checks = Vec::with_capacity(9);

    // 1. PipeWire Audio Sink & Mic
    let has_pipewire_tools = has_bin("pactl") && has_bin("pacat") && has_bin("parec");
    checks.push(DoctorCheck {
        id: "pipewire_audio".to_string(),
        name: "PipeWire Audio & Virtual Mic".to_string(),
        category: "audio".to_string(),
        status: if has_pipewire_tools { "ok" } else { "missing" }.to_string(),
        detail: if has_pipewire_tools {
            "pactl, pacat, and parec ready for Ecosystem_Audio & Ecosystem_Mic".to_string()
        } else {
            "Missing pactl/pacat/parec — audio routing and Continuity Mic unavailable".to_string()
        },
        fix_command: if has_pipewire_tools {
            None
        } else {
            Some("sudo pacman -S pipewire-pulse libpulse".to_string())
        },
    });

    // 2. Continuity Camera (ffmpeg + v4l2loopback)
    let has_ffmpeg = has_bin("ffmpeg");
    let has_v4l2 = Path::new("/dev/video10").exists();
    checks.push(DoctorCheck {
        id: "continuity_camera".to_string(),
        name: "Continuity Camera (v4l2loopback)".to_string(),
        category: "video".to_string(),
        status: match (has_ffmpeg, has_v4l2) {
            (true, true) => "ok",
            (true, false) => "warn",
            _ => "missing",
        }
        .to_string(),
        detail: match (has_ffmpeg, has_v4l2) {
            (true, true) => "ffmpeg ready and /dev/video10 virtual webcam active".to_string(),
            (true, false) => {
                "ffmpeg installed, but /dev/video10 not loaded (preview-only mode)".to_string()
            }
            _ => "ffmpeg not installed — Continuity Camera virtual webcam disabled".to_string(),
        },
        fix_command: match (has_ffmpeg, has_v4l2) {
            (true, true) => None,
            (true, false) => Some("bash tools/linux/setup_v4l2loopback.sh".to_string()),
            _ => Some("sudo pacman -S ffmpeg v4l2loopback-dkms".to_string()),
        },
    });

    // 3. Sidecar Display (GStreamer + pipewiresrc + HW H.264)
    let has_gst = has_bin("gst-launch-1.0");
    let has_pw_src = has_gst && has_gst_element("pipewiresrc");
    let hw_enc = detect_h264_encoder();
    checks.push(DoctorCheck {
        id: "sidecar_gstreamer".to_string(),
        name: "60 fps Sidecar (GStreamer PipeWire)".to_string(),
        category: "video".to_string(),
        status: if has_pw_src {
            "ok"
        } else if has_bin("spectacle") {
            "warn"
        } else {
            "missing"
        }
        .to_string(),
        detail: if has_pw_src {
            format!(
                "pipewiresrc active{}",
                hw_enc
                    .as_ref()
                    .map(|e| format!(" · encoder: {}", e))
                    .unwrap_or_default()
            )
        } else if has_bin("spectacle") {
            "GStreamer pipewiresrc missing — will use slower spectacle fallback".to_string()
        } else {
            "Neither GStreamer pipewiresrc nor spectacle found".to_string()
        },
        fix_command: if has_pw_src {
            None
        } else {
            Some("sudo pacman -S gstreamer gst-plugins-good gst-plugin-pipewire".to_string())
        },
    });

    // 4. Wayland / XDG Desktop Portal
    let has_portal = Path::new("/usr/lib/xdg-desktop-portal").exists()
        || Path::new("/usr/libexec/xdg-desktop-portal").exists()
        || has_bin("xdg-desktop-portal");
    checks.push(DoctorCheck {
        id: "xdg_portal".to_string(),
        name: "XDG Desktop Portal (Wayland Input & ScreenCast)".to_string(),
        category: "desktop".to_string(),
        status: if has_portal { "ok" } else { "warn" }.to_string(),
        detail: format!(
            "Session: {} · Portal {}",
            display_backend,
            if has_portal { "installed" } else { "not detected" }
        ),
        fix_command: if has_portal {
            None
        } else {
            Some("sudo pacman -S xdg-desktop-portal xdg-desktop-portal-kde".to_string())
        },
    });

    // 5. Keyring / Secret Service
    let keyring_ok = keyring_backend == "kwallet/secret-service";
    checks.push(DoctorCheck {
        id: "keyring".to_string(),
        name: "OS Keyring (KWallet / Secret Service)".to_string(),
        category: "security".to_string(),
        status: if keyring_ok { "ok" } else { "warn" }.to_string(),
        detail: format!("Active backend: {}", keyring_backend),
        fix_command: if keyring_ok {
            None
        } else {
            Some("sudo pacman -S libsecret kwallet".to_string())
        },
    });

    // 6. Desktop Notifications (notify-send)
    let has_notify = has_bin("notify-send");
    checks.push(DoctorCheck {
        id: "notifications".to_string(),
        name: "Desktop Notifications (notify-send)".to_string(),
        category: "desktop".to_string(),
        status: if has_notify { "ok" } else { "missing" }.to_string(),
        detail: if has_notify {
            "Native KDE alerts, Handoff URLs & Dismiss actions enabled".to_string()
        } else {
            "notify-send missing — desktop alerts disabled".to_string()
        },
        fix_command: if has_notify {
            None
        } else {
            Some("sudo pacman -S libnotify".to_string())
        },
    });

    // 7. MPRIS2 Media Sync (playerctl)
    let has_playerctl = has_bin("playerctl");
    checks.push(DoctorCheck {
        id: "mpris_media".to_string(),
        name: "Now Playing Media Sync (playerctl)".to_string(),
        category: "audio".to_string(),
        status: if has_playerctl { "ok" } else { "warn" }.to_string(),
        detail: if has_playerctl {
            "MPRIS2 bidirectional media controls ready".to_string()
        } else {
            "playerctl not installed — Now Playing sync disabled".to_string()
        },
        fix_command: if has_playerctl {
            None
        } else {
            Some("sudo pacman -S playerctl".to_string())
        },
    });

    // 8. ADB Fast Remote (optional for TV)
    let has_adb = has_bin("adb");
    checks.push(DoctorCheck {
        id: "adb_remote".to_string(),
        name: "ADB Fast Remote & TV Control".to_string(),
        category: "remote".to_string(),
        status: if has_adb { "ok" } else { "warn" }.to_string(),
        detail: if has_adb {
            "adb ready for ~2 ms Android TV remote & scrcpy mirror".to_string()
        } else {
            "adb not installed (Wi-Fi Accessibility control still works for Phone)".to_string()
        },
        fix_command: if has_adb {
            None
        } else {
            Some("sudo pacman -S android-tools".to_string())
        },
    });

    // 9. KDE Dolphin Context Menu
    let dolphin_menu_ok = std::env::var("HOME")
        .map(|h| {
            Path::new(&h)
                .join(".local/share/kio/servicemenus/ecosystem-send.desktop")
                .exists()
        })
        .unwrap_or(false);
    checks.push(DoctorCheck {
        id: "dolphin_menu".to_string(),
        name: "KDE Dolphin Right-Click Quick Share".to_string(),
        category: "desktop".to_string(),
        status: if dolphin_menu_ok { "ok" } else { "warn" }.to_string(),
        detail: if dolphin_menu_ok {
            "Send via Ecosystem menu installed in Dolphin".to_string()
        } else {
            "Dolphin service menu not installed yet".to_string()
        },
        fix_command: if dolphin_menu_ok {
            None
        } else {
            Some("bash tools/kde/install_dolphin_menu.sh".to_string())
        },
    });

    let healthy_count = checks.iter().filter(|c| c.status == "ok").count();
    let total_count = checks.len();
    DoctorReport {
        healthy_count,
        total_count,
        checks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doctor_returns_complete_structured_report() {
        let report = run_diagnostics("kwallet/secret-service", "wayland");
        assert_eq!(report.total_count, 9);
        assert_eq!(report.checks.len(), 9);
        assert!(report.healthy_count <= report.total_count);
        for c in &report.checks {
            assert!(!c.id.is_empty());
            assert!(!c.name.is_empty());
            assert!(!c.detail.is_empty());
            assert!(matches!(c.status.as_str(), "ok" | "warn" | "missing"));
        }
    }
}
