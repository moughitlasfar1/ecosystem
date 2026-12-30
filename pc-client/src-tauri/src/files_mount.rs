//! Wireless Pixel file browser / KDE Dolphin WebDAV mount manager.
//!
//! Uses KDE's native `kio_http` WebDAV worker (`dolphin` / `kioclient`) by default —
//! zero extra packages required on CachyOS KDE Plasma 6.8.4 — with graceful fallback
//! detection and automatic token wiping on peer disconnect or app shutdown.
//!
//! Security:
//! - The per-session WebDAV token is NEVER serialized into `PhoneMountStatus` or logged.
//! - Only validated numeric ports and safe LAN hosts are accepted when constructing URLs.

use std::process::{Child, Command};
use std::sync::Mutex;

use serde::Serialize;
use tokio::sync::Notify;

#[derive(Debug, Clone, Serialize)]
pub struct PixelMediaEndpoint {
    pub online: bool,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub token: String,
    pub roots: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PhoneMountStatus {
    pub phone_sharing: bool,
    pub mounted: bool,
    /// "dolphin_kio" | "rclone_fuse" | "none"
    pub backend: String,
    pub protocol: String,
    /// Redacted display URL (NEVER contains session token).
    pub endpoint_display: Option<String>,
    pub mount_point: Option<String>,
    pub roots: Vec<String>,
    pub all_files_granted: Option<bool>,
    pub dolphin_available: bool,
    pub kioclient_available: bool,
    pub rclone_available: bool,
    pub error: Option<String>,
    pub detail: String,
}

#[derive(Default)]
struct MountState {
    owner_device_id: Option<String>,
    phone_sharing: bool,
    mounted: bool,
    backend: String,
    protocol: String,
    host: Option<String>,
    port: Option<u16>,
    username: Option<String>,
    token: Option<String>,
    roots: Vec<String>,
    all_files_granted: Option<bool>,
    error: Option<String>,
    mount_point: Option<String>,
    fuse_child: Option<Child>,
}

impl MountState {
    fn clear_session(&mut self) {
        if let Some(mut child) = self.fuse_child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        #[cfg(target_os = "linux")]
        if let Some(mp) = self.mount_point.take() {
            let _ = Command::new("fusermount3").args(["-u", &mp]).status();
        }
        #[cfg(not(target_os = "linux"))]
        {
            self.mount_point = None;
        }
        self.owner_device_id = None;
        self.phone_sharing = false;
        self.mounted = false;
        self.backend.clear();
        self.host = None;
        self.port = None;
        self.username = None;
        self.token = None;
        self.roots.clear();
    }
}

fn has_binary(name: &str) -> bool {
    Command::new("which")
        .arg(name)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub fn is_safe_host(host: &str) -> bool {
    let trimmed = host.trim();
    if trimmed.is_empty() || trimmed.len() > 253 {
        return false;
    }
    trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '-' | '[' | ']'))
}

fn url_encode_userinfo(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

pub fn build_webdav_url(
    host: &str,
    port: u16,
    username: &str,
    token: &str,
) -> Result<String, String> {
    build_webdav_url_with_path(host, port, username, token, None)
}

pub fn build_webdav_url_with_path(
    host: &str,
    port: u16,
    username: &str,
    token: &str,
    subpath: Option<&str>,
) -> Result<String, String> {
    let clean_host = host.trim();
    if !is_safe_host(clean_host) {
        return Err("Invalid phone host address".to_string());
    }
    if port == 0 {
        return Err("Invalid WebDAV port".to_string());
    }
    if token.trim().is_empty() {
        return Err("Missing per-session WebDAV token".to_string());
    }
    let formatted_host = if clean_host.contains(':') && !clean_host.starts_with('[') {
        format!("[{}]", clean_host)
    } else {
        clean_host.to_string()
    };
    let clean_sub = subpath
        .map(|s| s.trim_matches('/'))
        .filter(|s| !s.is_empty() && !s.contains("..") && !s.contains('\\'))
        .map(|s| format!("{}/", s))
        .unwrap_or_default();
    Ok(format!(
        "webdav://{}:{}@{}:{}/{}",
        url_encode_userinfo(username.trim()),
        url_encode_userinfo(token.trim()),
        formatted_host,
        port,
        clean_sub
    ))
}

pub fn build_redacted_webdav_url(host: &str, port: u16) -> Option<String> {
    let clean_host = host.trim();
    if !is_safe_host(clean_host) || port == 0 {
        return None;
    }
    let formatted_host = if clean_host.contains(':') && !clean_host.starts_with('[') {
        format!("[{}]", clean_host)
    } else {
        clean_host.to_string()
    };
    Some(format!("webdav://{}:{}/", formatted_host, port))
}

pub struct FilesMountManager {
    state: Mutex<MountState>,
    pub status_notify: Notify,
}

impl Default for FilesMountManager {
    fn default() -> Self {
        Self::new()
    }
}

impl FilesMountManager {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(MountState {
                protocol: "webdav".to_string(),
                ..MountState::default()
            }),
            status_notify: Notify::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_from_phone(
        &self,
        device_id: &str,
        remote_ip: Option<&str>,
        active: bool,
        protocol: String,
        host: Option<String>,
        port: Option<u16>,
        username: Option<String>,
        token: Option<String>,
        roots: Option<Vec<String>>,
        all_files_granted: Option<bool>,
        error: Option<String>,
    ) {
        if let Ok(mut g) = self.state.lock() {
            if !active {
                let was_owner = g.owner_device_id.as_deref() == Some(device_id)
                    || g.owner_device_id.is_none();
                if was_owner {
                    g.clear_session();
                    g.all_files_granted = all_files_granted;
                    g.error = error;
                }
            } else {
                g.owner_device_id = Some(device_id.to_string());
                g.phone_sharing = true;
                g.protocol = if protocol.is_empty() {
                    "webdav".to_string()
                } else {
                    protocol
                };
                let resolved_host = host
                    .filter(|h| !h.trim().is_empty() && h.trim() != "0.0.0.0")
                    .or_else(|| remote_ip.map(|ip| ip.to_string()));
                g.host = resolved_host;
                g.port = port;
                g.username = username.or_else(|| Some("ecosystem".to_string()));
                if token.is_some() {
                    g.token = token;
                }
                g.roots = roots.unwrap_or_default();
                g.all_files_granted = all_files_granted;
                g.error = error;
            }
        }
        self.status_notify.notify_waiters();
    }

    pub fn is_ready_to_open(&self) -> bool {
        self.state
            .lock()
            .map(|g| {
                g.phone_sharing
                    && g.host.is_some()
                    && g.port.unwrap_or(0) > 0
                    && g.token.as_deref().is_some_and(|t| !t.is_empty())
            })
            .unwrap_or(false)
    }

    /// Returns the live authenticated endpoint strictly for local `0600` IPC
    /// between `pc-client` and `ecosystem-gallery`. NEVER serialize into `PhoneMountStatus`.
    pub fn media_endpoint(&self) -> Option<PixelMediaEndpoint> {
        let g = self.state.lock().ok()?;
        if !g.phone_sharing {
            return None;
        }
        let host = g.host.as_deref()?.trim().to_string();
        let port = g.port?;
        let token = g.token.as_deref()?.trim().to_string();
        if !is_safe_host(&host) || port == 0 || token.is_empty() {
            return None;
        }
        Some(PixelMediaEndpoint {
            online: true,
            host,
            port,
            username: g.username.clone().unwrap_or_else(|| "ecosystem".to_string()),
            token,
            roots: g.roots.clone(),
        })
    }

    pub fn open_in_dolphin(&self) -> Result<PhoneMountStatus, String> {
        self.open_in_dolphin_subpath(None)
    }

    pub fn open_in_dolphin_subpath(&self, subpath: Option<&str>) -> Result<PhoneMountStatus, String> {
        let url = {
            let g = self
                .state
                .lock()
                .map_err(|_| "Mount state lock poisoned".to_string())?;
            if !g.phone_sharing {
                return Err("Phone file sharing is not active".to_string());
            }
            let host = g.host.as_deref().unwrap_or("");
            let port = g.port.unwrap_or(0);
            let user = g.username.as_deref().unwrap_or("ecosystem");
            let token = g.token.as_deref().unwrap_or("");
            build_webdav_url_with_path(host, port, user, token, subpath)?
        };

        #[cfg(target_os = "linux")]
        {
            let backend = if has_binary("dolphin") {
                Command::new("dolphin")
                    .arg(&url)
                    .spawn()
                    .map_err(|e| format!("Failed to launch Dolphin: {}", e))?;
                "dolphin_kio".to_string()
            } else if has_binary("kioclient") {
                Command::new("kioclient")
                    .args(["exec", &url])
                    .spawn()
                    .map_err(|e| format!("Failed to launch kioclient: {}", e))?;
                "dolphin_kio".to_string()
            } else {
                return Err(
                    "Dolphin / kioclient not found. Install dolphin + kio-extras.".to_string(),
                );
            };
            if let Ok(mut g) = self.state.lock() {
                g.mounted = true;
                g.backend = backend;
                g.error = None;
            }
            Ok(self.status())
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = url;
            Err("Mounting Pixel files in Dolphin is Linux/KDE-only".to_string())
        }
    }

    pub fn unmount_local(&self) {
        if let Ok(mut g) = self.state.lock() {
            g.clear_session();
            g.error = None;
        }
        self.status_notify.notify_waiters();
    }

    pub fn on_peer_disconnected(&self, device_id: &str) {
        let mut changed = false;
        if let Ok(mut g) = self.state.lock() {
            if g.owner_device_id.as_deref() == Some(device_id) {
                g.clear_session();
                changed = true;
            }
        }
        if changed {
            self.status_notify.notify_waiters();
        }
    }

    pub fn cleanup_all(&self) {
        self.unmount_local();
    }

    pub fn status(&self) -> PhoneMountStatus {
        let dolphin_available = cfg!(target_os = "linux") && has_binary("dolphin");
        let kioclient_available = cfg!(target_os = "linux") && has_binary("kioclient");
        let rclone_available = cfg!(target_os = "linux") && has_binary("rclone");

        let g = match self.state.lock() {
            Ok(g) => g,
            Err(_) => {
                return PhoneMountStatus {
                    phone_sharing: false,
                    mounted: false,
                    backend: "none".to_string(),
                    protocol: "webdav".to_string(),
                    endpoint_display: None,
                    mount_point: None,
                    roots: Vec::new(),
                    all_files_granted: None,
                    dolphin_available,
                    kioclient_available,
                    rclone_available,
                    error: Some("State lock poisoned".to_string()),
                    detail: "Unavailable".to_string(),
                };
            }
        };

        let endpoint_display = match (g.host.as_deref(), g.port) {
            (Some(h), Some(p)) if g.phone_sharing => build_redacted_webdav_url(h, p),
            _ => None,
        };
        let detail = if let Some(ref err) = g.error {
            err.clone()
        } else if g.mounted {
            "Mounted in Dolphin (WebDAV)".to_string()
        } else if g.phone_sharing {
            "Phone ready — click Mount in Dolphin".to_string()
        } else if !dolphin_available && !kioclient_available && cfg!(target_os = "linux") {
            "Install dolphin + kio-extras".to_string()
        } else {
            "Off".to_string()
        };

        PhoneMountStatus {
            phone_sharing: g.phone_sharing,
            mounted: g.mounted,
            backend: if g.backend.is_empty() {
                "none".to_string()
            } else {
                g.backend.clone()
            },
            protocol: g.protocol.clone(),
            endpoint_display,
            mount_point: g.mount_point.clone(),
            roots: g.roots.clone(),
            all_files_granted: g.all_files_granted,
            dolphin_available,
            kioclient_available,
            rclone_available,
            error: g.error.clone(),
            detail,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_and_validates_webdav_urls_without_leaking_token_in_status() {
        let secret = "deadbeef0123456789abcdef";
        let full = build_webdav_url("192.168.1.35", 45123, "ecosystem", secret).expect("url");
        assert_eq!(full, format!("webdav://ecosystem:{}@192.168.1.35:45123/", secret));

        let v6 = build_webdav_url("fe80::1", 8080, "eco", "tok/1").expect("v6");
        assert_eq!(v6, "webdav://eco:tok%2F1@[fe80::1]:8080/");

        assert!(build_webdav_url("bad host;rm -rf /", 8080, "eco", "tok").is_err());
        assert!(build_webdav_url("192.168.1.35", 0, "eco", "tok").is_err());
        assert!(build_webdav_url("192.168.1.35", 8080, "eco", "").is_err());

        let mgr = FilesMountManager::new();
        mgr.update_from_phone(
            "phone-1",
            Some("192.168.1.35"),
            true,
            "webdav".to_string(),
            None,
            Some(45123),
            Some("ecosystem".to_string()),
            Some(secret.to_string()),
            Some(vec!["DCIM".to_string(), "Download".to_string()]),
            Some(true),
            None,
        );
        assert!(mgr.is_ready_to_open());
        let json = serde_json::to_string(&mgr.status()).expect("serialize");
        assert!(!json.contains(secret));
        assert!(json.contains("webdav://192.168.1.35:45123/"));

        // Unrelated peer disconnect must not clear phone-1's share.
        mgr.on_peer_disconnected("tv-1");
        assert!(mgr.is_ready_to_open());

        // Owning peer disconnect wipes token and resets state.
        mgr.on_peer_disconnected("phone-1");
        assert!(!mgr.is_ready_to_open());
        assert!(!mgr.status().phone_sharing);
    }
}
