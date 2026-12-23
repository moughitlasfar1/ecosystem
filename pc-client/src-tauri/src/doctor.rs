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

fn has_ports_allowed(text: &str) -> bool {
    text.contains("8900") && text.contains("8901")
}

pub fn evaluate_firewall_output(
    ufw_out: Option<&str>,
    firewalld_out: Option<&str>,
) -> (&'static str, String, Option<String>) {
    if let Some(ufw) = ufw_out {
        let lower = ufw.to_ascii_lowercase();
        if lower.contains("status: active") && !has_ports_allowed(ufw) {
            return (
                "warn",
                "Your Linux firewall may be blocking devices on ports 8900/8901 — allow them so your phone and TV can connect.".to_string(),
                Some("sudo ufw allow 8900/tcp && sudo ufw allow 8901/tcp".to_string()),
            );
        }
    }

    if let Some(fw) = firewalld_out {
        if !has_ports_allowed(fw) {
            return (
                "warn",
                "Your Linux firewall may be blocking devices on ports 8900/8901 — allow them so your phone and TV can connect.".to_string(),
                Some(
                    "sudo firewall-cmd --permanent --add-port=8900-8901/tcp && sudo firewall-cmd --reload"
                        .to_string(),
                ),
            );
        }
    }

    (
        "ok",
        "Ports 8900 (encrypted mesh) and 8901 (media/guest) are not blocked by a local firewall"
            .to_string(),
        None,
    )
}

pub fn evaluate_lan_health(
    ip: Option<&str>,
    paired_count: usize,
    avahi_active: bool,
) -> (&'static str, String, Option<String>) {
    let valid_ip = ip
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with("127."));

    match valid_ip {
        None => (
            "missing",
            "No Wi-Fi or Ethernet address found — connect your PC and phone to the same network."
                .to_string(),
            Some("nmcli device status".to_string()),
        ),
        Some(lan_ip) => {
            if !avahi_active && paired_count == 0 {
                (
                    "warn",
                    "Your router or AP/Wi-Fi isolation may be blocking device discovery. Scan the QR code or type this PC's IP if devices don't appear automatically.".to_string(),
                    Some("sudo systemctl enable --now avahi-daemon".to_string()),
                )
            } else if paired_count == 0 {
                (
                    "warn",
                    format!(
                        "LAN ready at {}, but no devices paired yet. If your phone can't see this PC, your router may have AP/client isolation enabled — use the QR code.",
                        lan_ip
                    ),
                    None,
                )
            } else {
                (
                    "ok",
                    format!("LAN discovery active on {} (ports 8900 & 8901)", lan_ip),
                    None,
                )
            }
        }
    }
}

pub fn evaluate_windows_firewall_output(
    profile_out: Option<&str>,
    rules_out: Option<&str>,
) -> (&'static str, String, Option<String>) {
    let is_public = profile_out
        .map(|s| s.to_ascii_lowercase().contains("public"))
        .unwrap_or(false);
    let rules_text = rules_out.unwrap_or("");
    let has_8900 = rules_text.contains("8900");
    let has_8901 = rules_text.contains("8901");
    let has_5353 = rules_text.contains("5353");

    let mut missing = Vec::new();
    if !has_8900 || !has_8901 {
        missing.push("TCP 8900-8901");
    }
    if !has_5353 {
        missing.push("UDP 5353 (mDNS)");
    }

    if is_public || !missing.is_empty() {
        let mut reasons = Vec::new();
        if is_public {
            reasons.push("network profile is set to Public".to_string());
        }
        if !missing.is_empty() {
            reasons.push(format!("missing allow rule(s) for {}", missing.join(", ")));
        }
        let fix = "Set-NetConnectionProfile -NetworkCategory Private; New-NetFirewallRule -DisplayName 'Ecosystem TCP' -Direction Inbound -Protocol TCP -LocalPort 8900-8901 -Action Allow -Profile Private; New-NetFirewallRule -DisplayName 'Ecosystem mDNS' -Direction Inbound -Protocol UDP -LocalPort 5353 -Action Allow -Profile Private".to_string();
        return (
            "warn",
            format!(
                "Windows Firewall may block linking/transfers ({}) — run the PowerShell fix as Administrator or use manual IP/QR pairing.",
                reasons.join(" and ")
            ),
            Some(fix),
        );
    }

    (
        "ok",
        "Windows Firewall is Private and allows TCP 8900/8901 & UDP 5353 (mDNS)".to_string(),
        None,
    )
}

#[cfg(target_os = "windows")]
fn read_windows_firewall_status() -> (Option<String>, Option<String>) {
    let profile_out = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "Get-NetConnectionProfile | Select-Object -ExpandProperty NetworkCategory",
        ])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string());
    let rules_out = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "Get-NetFirewallRule -Enabled True -Direction Inbound -Action Allow | Get-NetFirewallPortFilter | Where-Object { $_.LocalPort -match '8900|8901|5353' } | Select-Object -ExpandProperty LocalPort",
        ])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string());
    (profile_out, rules_out)
}

fn read_ufw_status() -> Option<String> {
    if !has_bin("ufw") {
        return None;
    }
    let out = Command::new("ufw").arg("status").output().ok()?;
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    Some(combined)
}

fn read_firewalld_ports() -> Option<String> {
    if !has_bin("firewall-cmd") {
        return None;
    }
    let state = Command::new("firewall-cmd").arg("--state").output().ok()?;
    if !state.status.success() {
        return None;
    }
    let ports = Command::new("firewall-cmd")
        .arg("--list-ports")
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&ports.stdout).to_string())
}

fn is_avahi_or_mdns_active() -> bool {
    if has_bin("systemctl") {
        if let Ok(out) = Command::new("systemctl")
            .args(["is-active", "avahi-daemon"])
            .output()
        {
            if out.status.success() {
                return true;
            }
        }
    }
    // Embedded mdns-sd runs in-process on UDP 5353, so treat active mDNS resolver or loopback-free LAN as ready if avahi isn't masked
    has_bin("avahi-browse") || has_bin("avahi-daemon")
}

pub fn run_diagnostics(
    keyring_backend: &str,
    display_backend: &str,
    paired_count: usize,
) -> DoctorReport {
    let mut checks = Vec::with_capacity(11);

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

    // 10. Firewall Ports (8900 / 8901 / 5353)
    #[cfg(target_os = "windows")]
    let (fw_status, fw_detail, fw_fix) = {
        let (prof_out, rules_out) = read_windows_firewall_status();
        evaluate_windows_firewall_output(prof_out.as_deref(), rules_out.as_deref())
    };
    #[cfg(not(target_os = "windows"))]
    let (fw_status, fw_detail, fw_fix) = {
        let ufw_out = read_ufw_status();
        let fw_out = read_firewalld_ports();
        evaluate_firewall_output(ufw_out.as_deref(), fw_out.as_deref())
    };
    checks.push(DoctorCheck {
        id: "firewall_ports".to_string(),
        name: "Local Firewall (Ports 8900 & 8901)".to_string(),
        category: "network".to_string(),
        status: fw_status.to_string(),
        detail: fw_detail,
        fix_command: fw_fix,
    });

    // 11. LAN Discovery & Wi-Fi Isolation
    let lan_ip = local_ip_address::local_ip().ok().map(|ip| ip.to_string());
    let avahi_active = is_avahi_or_mdns_active();
    let (lan_status, lan_detail, lan_fix) =
        evaluate_lan_health(lan_ip.as_deref(), paired_count, avahi_active);
    checks.push(DoctorCheck {
        id: "lan_discovery".to_string(),
        name: "LAN Discovery & Wi-Fi Isolation".to_string(),
        category: "network".to_string(),
        status: lan_status.to_string(),
        detail: lan_detail,
        fix_command: lan_fix,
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
        let report = run_diagnostics("kwallet/secret-service", "wayland", 1);
        assert_eq!(report.total_count, 11);
        assert_eq!(report.checks.len(), 11);
        assert!(report.healthy_count <= report.total_count);
        for c in &report.checks {
            assert!(!c.id.is_empty());
            assert!(!c.name.is_empty());
            assert!(!c.detail.is_empty());
            assert!(matches!(c.status.as_str(), "ok" | "warn" | "missing"));
        }
    }

    #[test]
    fn firewall_evaluator_detects_blocking_and_allows_open_ports() {
        let (st, detail, fix) = evaluate_firewall_output(Some("Status: active\n22/tcp ALLOW"), None);
        assert_eq!(st, "warn");
        assert!(detail.contains("firewall"));
        assert!(fix.unwrap().contains("ufw allow 8900/tcp"));

        let (st_ok, _, fix_ok) = evaluate_firewall_output(
            Some("Status: active\n8900/tcp ALLOW\n8901/tcp ALLOW"),
            None,
        );
        assert_eq!(st_ok, "ok");
        assert!(fix_ok.is_none());

        let (st_fw, _, fix_fw) = evaluate_firewall_output(None, Some("22/tcp"));
        assert_eq!(st_fw, "warn");
        assert!(fix_fw.unwrap().contains("firewall-cmd"));

        let (st_fw_ok, _, _) = evaluate_firewall_output(None, Some("8900-8901/tcp"));
        assert_eq!(st_fw_ok, "ok");
    }

    #[test]
    fn lan_evaluator_diagnoses_loopback_isolation_and_healthy_state() {
        let (st_none, detail_none, fix_none) = evaluate_lan_health(Some("127.0.0.1"), 0, false);
        assert_eq!(st_none, "missing");
        assert!(detail_none.contains("No Wi-Fi or Ethernet"));
        assert!(fix_none.is_some());

        let (st_iso, detail_iso, fix_iso) = evaluate_lan_health(Some("192.168.1.10"), 0, false);
        assert_eq!(st_iso, "warn");
        assert!(detail_iso.contains("isolation"));
        assert!(fix_iso.unwrap().contains("avahi-daemon"));

        let (st_ok, detail_ok, fix_ok) = evaluate_lan_health(Some("192.168.1.10"), 2, true);
        assert_eq!(st_ok, "ok");
        assert!(detail_ok.contains("192.168.1.10"));
        assert!(fix_ok.is_none());
    }

    #[test]
    fn windows_firewall_evaluator_flags_public_profile_and_missing_ports() {
        let (st_pub, detail_pub, fix_pub) =
            evaluate_windows_firewall_output(Some("Public\r\n"), Some("8900\r\n8901\r\n5353\r\n"));
        assert_eq!(st_pub, "warn");
        assert!(detail_pub.contains("Public"));
        assert!(fix_pub.unwrap().contains("Set-NetConnectionProfile"));

        let (st_ports, detail_ports, fix_ports) =
            evaluate_windows_firewall_output(Some("Private\r\n"), Some(""));
        assert_eq!(st_ports, "warn");
        assert!(detail_ports.contains("8900-8901"));
        assert!(detail_ports.contains("5353"));
        assert!(fix_ports.unwrap().contains("New-NetFirewallRule"));

        let (st_ok, _, fix_ok) =
            evaluate_windows_firewall_output(Some("Private\r\n"), Some("8900\r\n8901\r\n5353\r\n"));
        assert_eq!(st_ok, "ok");
        assert!(fix_ok.is_none());
    }
}
