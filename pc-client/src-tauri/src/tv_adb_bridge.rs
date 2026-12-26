use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde::Serialize;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, Notify};

use crate::pairing::PairingManager;
use crate::protocol::{EcosystemEvent, WireEnvelope};
use crate::tv_voice::{self, TvSearchAction, TvVoiceManager};

const FAST_INPUT_DEX: &[u8] = include_bytes!("../../../tools/fast-input/fast_input.dex");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeviceTarget {
    Tv,
    Phone,
}

impl DeviceTarget {
    pub fn from_str(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "phone" | "mobile" => Self::Phone,
            _ => Self::Tv,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Phone => "phone",
            Self::Tv => "tv",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AdbDeviceInfo {
    pub target: String,
    pub serial: String,
    pub model: String,
    pub width: u32,
    pub height: u32,
}

pub enum DeviceCommand {
    KeyCode { target: DeviceTarget, code: u16 },
    LongPressKeyCode { target: DeviceTarget, code: u16 },
    LaunchApp { target: DeviceTarget, package_name: String },
    Text { target: DeviceTarget, text: String },
    Tap { target: DeviceTarget, x: i32, y: i32 },
    Swipe {
        target: DeviceTarget,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        duration_ms: u32,
    },
    MouseMove {
        target: DeviceTarget,
        dx: f32,
        dy: f32,
    },
    MouseClick {
        target: DeviceTarget,
        button: String,
        state: String,
    },
    MouseScroll {
        target: DeviceTarget,
        dx: f32,
        dy: f32,
    },
    MouseHide {
        target: DeviceTarget,
    },
    ExpandNotifications { target: DeviceTarget },
}

pub fn format_mouse_move_command(dx: f32, dy: f32) -> Option<String> {
    if !dx.is_finite() || !dy.is_finite() {
        return None;
    }
    Some(format!(
        "mouse_move {:.2} {:.2}\n",
        dx.clamp(-2000.0, 2000.0),
        dy.clamp(-2000.0, 2000.0)
    ))
}

pub fn format_mouse_click_command(button: &str, state: &str) -> Option<String> {
    let clean_button = match button.trim().to_ascii_lowercase().as_str() {
        "left" => "left",
        "right" => "right",
        "middle" => "middle",
        _ => return None,
    };
    let clean_state = match state.trim().to_ascii_lowercase().as_str() {
        "click" => "click",
        "down" => "down",
        "up" => "up",
        _ => return None,
    };
    Some(format!("mouse_click {} {}\n", clean_button, clean_state))
}

pub fn format_mouse_scroll_command(dx: f32, dy: f32) -> Option<String> {
    if !dx.is_finite() || !dy.is_finite() {
        return None;
    }
    Some(format!(
        "mouse_scroll {:.2} {:.2}\n",
        dx.clamp(-500.0, 500.0),
        dy.clamp(-500.0, 500.0)
    ))
}

pub type TvCommand = DeviceCommand;

static CACHED_DEVICES: OnceLock<Arc<RwLock<Vec<AdbDeviceInfo>>>> = OnceLock::new();
static KNOWN_ADB_HOSTS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
static KNOWN_PHONE_ADB_HOSTS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();

pub fn is_valid_tcp_adb_endpoint(serial: &str) -> bool {
    let trimmed = serial.trim();
    let Some((host, port_str)) = trimmed.split_once(':') else {
        return false;
    };
    if port_str.contains(':') {
        return false;
    }
    let Ok(ip) = host.parse::<Ipv4Addr>() else {
        return false;
    };
    if ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() {
        return false;
    }
    matches!(port_str.parse::<u16>(), Ok(p) if p > 0)
}

fn known_adb_hosts_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .map(|h| h.join(".config"))
        })
        .unwrap_or_else(std::env::temp_dir);
    base.join("ecosystem-pc").join("adb_known_hosts.json")
}

pub fn load_known_adb_hosts_from(path: &Path) -> Vec<String> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_str::<Vec<String>>(&raw) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in parsed {
        let trimmed = item.trim().to_string();
        if is_valid_tcp_adb_endpoint(&trimmed) && !out.contains(&trimmed) {
            out.push(trimmed);
        }
    }
    out
}

pub fn save_known_adb_hosts_to(path: &Path, hosts: &[String]) {
    let mut clean = Vec::new();
    for h in hosts {
        let trimmed = h.trim().to_string();
        if is_valid_tcp_adb_endpoint(&trimmed) && !clean.contains(&trimmed) {
            clean.push(trimmed);
        }
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(&clean) {
        if std::fs::write(path, json).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(meta) = std::fs::metadata(path) {
                    let mut perms = meta.permissions();
                    perms.set_mode(0o600);
                    let _ = std::fs::set_permissions(path, perms);
                }
            }
        }
    }
}

fn known_adb_hosts_store() -> &'static Mutex<Vec<String>> {
    KNOWN_ADB_HOSTS.get_or_init(|| Mutex::new(load_known_adb_hosts_from(&known_adb_hosts_path())))
}

fn known_phone_adb_hosts_path() -> PathBuf {
    known_adb_hosts_path()
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("adb_known_phone_hosts.json")
}

fn known_phone_adb_hosts_store() -> &'static Mutex<Vec<String>> {
    KNOWN_PHONE_ADB_HOSTS
        .get_or_init(|| Mutex::new(load_known_adb_hosts_from(&known_phone_adb_hosts_path())))
}

pub fn record_known_phone_adb_host(serial: &str) {
    let trimmed = serial.trim();
    if !is_valid_tcp_adb_endpoint(trimmed) {
        return;
    }
    let store = known_phone_adb_hosts_store();
    if let Ok(mut guard) = store.lock() {
        if !guard.iter().any(|h| h == trimmed) {
            guard.push(trimmed.to_string());
            save_known_adb_hosts_to(&known_phone_adb_hosts_path(), &guard);
            println!("[Ecosystem][ADB] Persisted Phone TCP ADB host: {}", trimmed);
        }
    }
}

fn snapshot_known_phone_adb_hosts() -> Vec<String> {
    known_phone_adb_hosts_store()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

pub fn record_known_adb_host(serial: &str) {
    let trimmed = serial.trim();
    if !is_valid_tcp_adb_endpoint(trimmed) {
        return;
    }
    let store = known_adb_hosts_store();
    if let Ok(mut guard) = store.lock() {
        if !guard.iter().any(|h| h == trimmed) {
            guard.push(trimmed.to_string());
            save_known_adb_hosts_to(&known_adb_hosts_path(), &guard);
            println!("[Ecosystem][ADB] Persisted TV TCP ADB host: {}", trimmed);
        }
    }
}

fn snapshot_known_adb_hosts() -> Vec<String> {
    known_adb_hosts_store()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

fn try_adb_connect_blocking(host: &str) -> bool {
    let Ok(mut child) = Command::new("adb")
        .args(["connect", host])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };

    for _ in 0..35 {
        match child.try_wait() {
            Ok(Some(_)) => {
                let mut stdout_str = String::new();
                if let Some(mut out) = child.stdout.take() {
                    let _ = std::io::Read::read_to_string(&mut out, &mut stdout_str);
                }
                let lower = stdout_str.to_lowercase();
                return lower.contains("connected to") || lower.contains("already connected");
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    false
}

fn reconnect_missing_tv_adb(
    current_devices: &[AdbDeviceInfo],
    last_attempt: &mut HashMap<String, Instant>,
) -> bool {
    if current_devices.iter().any(|d| d.target == "tv") {
        return false;
    }
    let now = Instant::now();
    let mut connected_any = false;
    for host in snapshot_known_adb_hosts() {
        let due = last_attempt
            .get(&host)
            .map(|t| now.duration_since(*t) >= Duration::from_secs(20))
            .unwrap_or(true);
        if !due {
            continue;
        }
        last_attempt.insert(host.clone(), now);
        if try_adb_connect_blocking(&host) {
            println!("[Ecosystem][ADB] Auto-reconnected TV ADB at {}", host);
            connected_any = true;
            break;
        }
    }
    connected_any
}

/// Parses `adb mdns services` output for candidate phone wireless ADB endpoints,
/// excluding known TV IPs and preferring TLS-connect over legacy TCP `:5555`.
pub fn parse_mdns_phone_endpoints(output: &str, excluded_ips: &[String]) -> Vec<String> {
    let mut tls_eps = Vec::new();
    let mut tcp_eps = Vec::new();
    let mut other_eps = Vec::new();

    for line in output.lines() {
        let mut parts = line.split_whitespace();
        let Some(_instance) = parts.next() else {
            continue;
        };
        let Some(service_type) = parts.next() else {
            continue;
        };
        let Some(endpoint) = parts.next() else {
            continue;
        };
        if !is_valid_tcp_adb_endpoint(endpoint) {
            continue;
        }
        let Some(ip) = endpoint.split(':').next() else {
            continue;
        };
        if excluded_ips.iter().any(|ex| ex == ip) {
            continue;
        }
        let ep_owned = endpoint.to_string();
        if service_type.contains("_adb-tls-connect") {
            if !tls_eps.contains(&ep_owned) {
                tls_eps.push(ep_owned);
            }
        } else if service_type.contains("_adb._tcp") {
            if !tcp_eps.contains(&ep_owned) {
                tcp_eps.push(ep_owned);
            }
        } else if !other_eps.contains(&ep_owned) {
            other_eps.push(ep_owned);
        }
    }

    let mut out = tls_eps;
    for ep in tcp_eps.into_iter().chain(other_eps.into_iter()) {
        if !out.contains(&ep) {
            out.push(ep);
        }
    }
    out
}

fn reconnect_missing_phone_adb(
    current_devices: &[AdbDeviceInfo],
    last_attempt: &mut HashMap<String, Instant>,
) -> bool {
    if current_devices.iter().any(|d| d.target == "phone") {
        return false;
    }

    let mut excluded_ips: Vec<String> = current_devices
        .iter()
        .filter(|d| d.target == "tv")
        .filter_map(|d| d.serial.split(':').next().map(|s| s.to_string()))
        .collect();
    for tv_host in snapshot_known_adb_hosts() {
        if let Some(ip) = tv_host.split(':').next() {
            if !excluded_ips.iter().any(|ex| ex == ip) {
                excluded_ips.push(ip.to_string());
            }
        }
    }

    let mut candidates = Vec::new();
    if let Ok(mdns_out) = Command::new("adb").args(["mdns", "services"]).output() {
        if mdns_out.status.success() {
            let stdout = String::from_utf8_lossy(&mdns_out.stdout);
            candidates.extend(parse_mdns_phone_endpoints(&stdout, &excluded_ips));
        }
    }
    for saved in snapshot_known_phone_adb_hosts() {
        let Some(ip) = saved.split(':').next() else {
            continue;
        };
        if !excluded_ips.iter().any(|ex| ex == ip) && !candidates.contains(&saved) {
            candidates.push(saved);
        }
    }

    let now = Instant::now();
    for host in candidates {
        let key = format!("phone:{}", host);
        let due = last_attempt
            .get(&key)
            .map(|t| now.duration_since(*t) >= Duration::from_secs(20))
            .unwrap_or(true);
        if !due {
            continue;
        }
        last_attempt.insert(key, now);
        if try_adb_connect_blocking(&host) {
            println!("[Ecosystem][ADB] Auto-reconnected Phone ADB at {}", host);
            record_known_phone_adb_host(&host);
            return true;
        }
    }
    false
}

fn spawn_tv_mdns_browser() {
    let _ = std::thread::Builder::new()
        .name("ecosystem-tv-mdns-browser".to_string())
        .spawn(|| {
            let Ok(daemon) = mdns_sd::ServiceDaemon::new() else {
                return;
            };
            let Ok(rx) = daemon.browse(crate::discovery::SERVICE_TYPE) else {
                let _ = daemon.shutdown();
                return;
            };
            while let Ok(event) = rx.recv() {
                if let mdns_sd::ServiceEvent::ServiceResolved(info) = event {
                    if info.get_property_val_str("device_type") == Some("tv") {
                        for ip in info.get_addresses_v4() {
                            if !ip.is_loopback() && !ip.is_unspecified() {
                                record_known_adb_host(&format!("{}:5555", ip));
                            }
                        }
                    }
                }
            }
        });
}

fn device_cache() -> &'static Arc<RwLock<Vec<AdbDeviceInfo>>> {
    CACHED_DEVICES.get_or_init(|| {
        spawn_tv_mdns_browser();
        let mut initial = query_adb_devices_blocking();
        let mut last_reconnect_attempt: HashMap<String, Instant> = HashMap::new();
        let tv_reconnected = reconnect_missing_tv_adb(&initial, &mut last_reconnect_attempt);
        let phone_reconnected = reconnect_missing_phone_adb(&initial, &mut last_reconnect_attempt);
        if tv_reconnected || phone_reconnected {
            initial = query_adb_devices_blocking();
        }
        let initial_serials: Vec<String> = initial.iter().map(|d| d.serial.clone()).collect();
        let cache = Arc::new(RwLock::new(initial));
        let bg = Arc::clone(&cache);
        let _ = std::thread::Builder::new()
            .name("ecosystem-adb-poller".to_string())
            .spawn(move || {
                let mut last_tcp_check: HashMap<String, Instant> = HashMap::new();
                for serial in initial_serials {
                    last_tcp_check.insert(serial.clone(), Instant::now());
                    ensure_device_tcp_fast_input(&serial);
                }
                loop {
                    std::thread::sleep(Duration::from_secs(6));
                    let mut next = query_adb_devices_blocking();
                    let tv_ok = reconnect_missing_tv_adb(&next, &mut last_reconnect_attempt);
                    let phone_ok = reconnect_missing_phone_adb(&next, &mut last_reconnect_attempt);
                    if tv_ok || phone_ok {
                        next = query_adb_devices_blocking();
                    }
                    let now = Instant::now();
                    for dev in &next {
                        let due = last_tcp_check
                            .get(&dev.serial)
                            .map(|t| now.duration_since(*t) >= Duration::from_secs(30))
                            .unwrap_or(true);
                        if due {
                            last_tcp_check.insert(dev.serial.clone(), now);
                            ensure_device_tcp_fast_input(&dev.serial);
                        }
                    }
                    if let Ok(mut guard) = bg.write() {
                        *guard = next;
                    }
                }
            });
        cache
    })
}

/// Maps Ecosystem remote action names to Android `KEYCODE_*` integers.
pub fn tv_key_to_android_keycode(key: &str) -> Option<u16> {
    match key {
        "DpadUp" => Some(19),
        "DpadDown" => Some(20),
        "DpadLeft" => Some(21),
        "DpadRight" => Some(22),
        "DpadCenter" => Some(23),
        "Back" => Some(4),
        "Home" => Some(3),
        "Recents" | "AppSwitch" => Some(187),
        "Menu" => Some(82),
        "Voice" => Some(231),
        "Search" => Some(84),
        "VolumeUp" => Some(24),
        "VolumeDown" => Some(25),
        "VolumeMute" => Some(164),
        "ChannelUp" => Some(166),
        "ChannelDown" => Some(167),
        "MediaPlayPause" => Some(85),
        "MediaPlay" => Some(126),
        "MediaPause" => Some(127),
        "MediaStop" => Some(86),
        "MediaRewind" => Some(89),
        "MediaFastForward" => Some(90),
        "MediaNext" => Some(87),
        "MediaPrev" => Some(88),
        "Info" => Some(165),
        "TvInput" => Some(178),
        "Power" => Some(26),
        "WakeUp" => Some(224),
        "Camera" => Some(27),
        "Return" => Some(66),
        "Backspace" | "Delete" => Some(67),
        "ForwardDelete" => Some(112),
        "Num0" => Some(7),
        "Num1" => Some(8),
        "Num2" => Some(9),
        "Num3" => Some(10),
        "Num4" => Some(11),
        "Num5" => Some(12),
        "Num6" => Some(13),
        "Num7" => Some(14),
        "Num8" => Some(15),
        "Num9" => Some(16),
        _ => None,
    }
}

/// Returns true for key actions that belong to Android TV remote control (not PC desktop typing).
pub fn is_tv_remote_key(key: &str) -> bool {
    matches!(
        key,
        "DpadUp"
            | "DpadDown"
            | "DpadLeft"
            | "DpadRight"
            | "DpadCenter"
            | "Back"
            | "Home"
            | "Menu"
            | "Voice"
            | "Search"
            | "VolumeUp"
            | "VolumeDown"
            | "VolumeMute"
            | "ChannelUp"
            | "ChannelDown"
            | "MediaPlayPause"
            | "MediaPlay"
            | "MediaPause"
            | "MediaStop"
            | "MediaRewind"
            | "MediaFastForward"
            | "MediaNext"
            | "MediaPrev"
            | "Info"
            | "TvInput"
            | "Power"
            | "Num0"
            | "Num1"
            | "Num2"
            | "Num3"
            | "Num4"
            | "Num5"
            | "Num6"
            | "Num7"
            | "Num8"
            | "Num9"
    )
}

/// Spawns a dedicated worker thread holding persistent `FastInputDaemon` (`app_process`) pipes
/// for BOTH Android TV and Android Phone (~2ms per key/tap/swipe instead of ~2000ms for `input keyevent`).
pub fn spawn_tv_adb_bridge() -> mpsc::UnboundedSender<DeviceCommand> {
    // Initialize background device cache immediately
    let _ = device_cache();
    let (tx, mut rx) = mpsc::unbounded_channel::<DeviceCommand>();

    std::thread::Builder::new()
        .name("ecosystem-fast-adb-controller".to_string())
        .spawn(move || {
            let mut sessions: HashMap<DeviceTarget, (String, Child, ChildStdin)> = HashMap::new();

            // Pre-warm both TV and Phone FastInputDaemon sessions at startup so even the first press is instant
            for target in [DeviceTarget::Tv, DeviceTarget::Phone] {
                if let Some(sess) = open_fast_input_session(target) {
                    sessions.insert(target, sess);
                }
            }

            while let Some(cmd) = rx.blocking_recv() {
                match cmd {
                    DeviceCommand::LaunchApp {
                        target,
                        package_name,
                    } => {
                        if !is_safe_package_name(&package_name) {
                            eprintln!("[Ecosystem][ADB] Rejected invalid package: {}", package_name);
                            continue;
                        }
                        spawn_oneshot_shell(
                            target,
                            if target == DeviceTarget::Tv {
                                format!(
                                    "monkey -p {0} -c android.intent.category.LEANBACK_LAUNCHER 1 >/dev/null 2>&1 || monkey -p {0} 1 >/dev/null 2>&1",
                                    package_name
                                )
                            } else {
                                format!(
                                    "monkey -p {0} -c android.intent.category.LAUNCHER 1 >/dev/null 2>&1 || monkey -p {0} 1 >/dev/null 2>&1",
                                    package_name
                                )
                            },
                        );
                        continue;
                    }
                    DeviceCommand::ExpandNotifications { target } => {
                        spawn_oneshot_shell(target, "cmd statusbar expand-notifications".to_string());
                        continue;
                    }
                    other => {
                        let (target, line) = match other {
                            DeviceCommand::KeyCode { target, code } => {
                                (target, format!("key {}\n", code))
                            }
                            DeviceCommand::LongPressKeyCode { target, code } => {
                                (target, format!("longpress {}\n", code))
                            }
                            DeviceCommand::Tap { target, x, y } => {
                                (target, format!("tap {} {}\n", x, y))
                            }
                            DeviceCommand::Swipe {
                                target,
                                x1,
                                y1,
                                x2,
                                y2,
                                duration_ms,
                            } => (
                                target,
                                format!("swipe {} {} {} {} {}\n", x1, y1, x2, y2, duration_ms),
                            ),
                            DeviceCommand::MouseMove { target, dx, dy } => {
                                let Some(line) = format_mouse_move_command(dx, dy) else {
                                    continue;
                                };
                                (target, line)
                            }
                            DeviceCommand::MouseClick {
                                target,
                                button,
                                state,
                            } => {
                                let Some(line) = format_mouse_click_command(&button, &state) else {
                                    continue;
                                };
                                (target, line)
                            }
                            DeviceCommand::MouseScroll { target, dx, dy } => {
                                let Some(line) = format_mouse_scroll_command(dx, dy) else {
                                    continue;
                                };
                                (target, line)
                            }
                            DeviceCommand::MouseHide { target } => {
                                (target, "mouse_hide\n".to_string())
                            }
                            DeviceCommand::Text { target, text } => {
                                let clean = text.replace(['\r', '\n'], " ");
                                if clean.is_empty() {
                                    continue;
                                }
                                (target, format!("text {}\n", clean))
                            }
                            DeviceCommand::LaunchApp { .. }
                            | DeviceCommand::ExpandNotifications { .. } => unreachable!(),
                        };

                        if !sessions.contains_key(&target) {
                            if let Some(sess) = open_fast_input_session(target) {
                                sessions.insert(target, sess);
                            }
                        }

                        let mut sent = false;
                        if let Some((_, _, ref mut stdin)) = sessions.get_mut(&target) {
                            if stdin.write_all(line.as_bytes()).is_ok() && stdin.flush().is_ok() {
                                sent = true;
                            }
                        }

                        if !sent {
                            if let Some((_, mut child, _)) = sessions.remove(&target) {
                                let _ = child.kill();
                                let _ = child.wait();
                            }
                            if let Some(mut sess) = open_fast_input_session(target) {
                                let _ = sess.2.write_all(line.as_bytes());
                                let _ = sess.2.flush();
                                sessions.insert(target, sess);
                            }
                        }
                    }
                }
            }

            for (_, (_, mut child, _)) in sessions {
                let _ = child.kill();
                let _ = child.wait();
            }
        })
        .expect("Failed to spawn fast ADB controller thread");

    tx
}

fn spawn_oneshot_shell(target: DeviceTarget, script: String) {
    let Some(serial) = find_serial_for_target(target) else {
        return;
    };
    let _ = Command::new("adb")
        .args(["-s", &serial, "shell", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

fn is_safe_package_name(pkg: &str) -> bool {
    !pkg.is_empty()
        && pkg.len() <= 160
        && pkg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
}

/// Fast non-blocking read from the background-refreshed ADB device cache (<0.1ms).
pub fn list_connected_adb_devices() -> Vec<AdbDeviceInfo> {
    device_cache()
        .read()
        .map(|v| v.clone())
        .unwrap_or_default()
}

/// Classifies an ADB target as `"phone"` or `"tv"` using model heuristics before `:5555` fallback.
pub fn classify_adb_target(serial: &str, model: &str) -> &'static str {
    let m = model.to_lowercase();
    let phone_tokens = [
        "pixel", "phone", "galaxy", "oneplus", "redmi", "xiaomi", "nothing", "moto", "oppo",
        "vivo", "realme", "poco",
    ];
    if phone_tokens.iter().any(|t| m.contains(t)) {
        return "phone";
    }
    let tv_tokens = [
        "tv", "shield", "chromecast", "bravia", "fire", "onn", "mi box", "bangbae", "infiniton",
    ];
    if tv_tokens.iter().any(|t| m.contains(t)) {
        return "tv";
    }
    if serial.ends_with(":5555") {
        "tv"
    } else {
        "phone"
    }
}

fn query_adb_devices_blocking() -> Vec<AdbDeviceInfo> {
    let Ok(output) = Command::new("adb").args(["devices", "-l"]).output() else {
        return Vec::new();
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut devices = Vec::new();

    for line in stdout.lines().skip(1) {
        let mut parts = line.split_whitespace();
        let Some(serial) = parts.next() else {
            continue;
        };
        let Some(state) = parts.next() else {
            continue;
        };
        if state != "device" {
            continue;
        }

        let model = parts
            .find_map(|tok| tok.strip_prefix("model:"))
            .unwrap_or("Android Device")
            .replace('_', " ");

        let target = classify_adb_target(serial, &model);
        if target == "tv" && is_valid_tcp_adb_endpoint(serial) {
            record_known_adb_host(serial);
        } else if target == "phone" && is_valid_tcp_adb_endpoint(serial) {
            record_known_phone_adb_host(serial);
        }
        let (width, height) = if target == "tv" {
            (1920, 1080)
        } else {
            (1008, 2244)
        };

        devices.push(AdbDeviceInfo {
            target: target.to_string(),
            serial: serial.to_string(),
            model,
            width,
            height,
        });
    }

    devices
}

pub fn find_serial_for_target(target: DeviceTarget) -> Option<String> {
    let devices = list_connected_adb_devices();
    match target {
        DeviceTarget::Tv => devices
            .iter()
            .find(|d| d.target == "tv" && d.model.to_lowercase().contains("tv"))
            .or_else(|| devices.iter().find(|d| d.target == "tv"))
            .map(|d| d.serial.clone()),
        DeviceTarget::Phone => devices
            .iter()
            .find(|d| d.target == "phone" && d.serial.ends_with(":5555"))
            .or_else(|| devices.iter().find(|d| d.target == "phone"))
            .map(|d| d.serial.clone()),
    }
}

fn ensure_tv_adb_serial_blocking() -> Option<String> {
    if let Some(serial) = find_serial_for_target(DeviceTarget::Tv) {
        return Some(serial);
    }
    for host in snapshot_known_adb_hosts() {
        if try_adb_connect_blocking(&host) {
            let next = query_adb_devices_blocking();
            let found = next
                .iter()
                .find(|d| d.target == "tv" && d.model.to_lowercase().contains("tv"))
                .or_else(|| next.iter().find(|d| d.target == "tv"))
                .map(|d| d.serial.clone());
            if let Some(cache) = CACHED_DEVICES.get() {
                if let Ok(mut guard) = cache.write() {
                    *guard = next;
                }
            }
            return found.or(Some(host));
        }
    }
    None
}

pub fn is_ecosystem_foreground_on_tv_blocking() -> Option<bool> {
    let serial = ensure_tv_adb_serial_blocking()?;
    let output = Command::new("adb")
        .args(["-s", &serial, "shell", "dumpsys", "window"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut saw_focus = false;
    for line in stdout.lines() {
        if line.contains("mCurrentFocus=") || line.contains("mFocusedApp=") {
            saw_focus = true;
            if line.contains("com.ecosystem.client") {
                return Some(true);
            }
        }
    }
    if saw_focus {
        Some(false)
    } else {
        None
    }
}

pub fn launch_ecosystem_on_tv_blocking() -> Result<String, String> {
    let serial = ensure_tv_adb_serial_blocking()
        .ok_or_else(|| "No reachable Android TV ADB endpoint found.".to_string())?;
    let output = Command::new("adb")
        .args([
            "-s",
            &serial,
            "shell",
            "am",
            "start",
            "-n",
            "com.ecosystem.client/.MainActivity",
        ])
        .output()
        .map_err(|e| format!("Failed to run adb am start: {}", e))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("adb am start failed: {}", stderr.trim()));
    }
    Ok(serial)
}

pub fn launch_ecosystem_pair_on_tv_blocking(
    pc_ip: &str,
    ws_port: u16,
    pin: &str,
) -> Result<String, String> {
    if pc_ip.parse::<Ipv4Addr>().is_err() {
        return Err(format!("Invalid PC IPv4 address for TV pairing: {}", pc_ip));
    }
    if ws_port == 0 {
        return Err("Invalid WebSocket port for TV pairing.".to_string());
    }
    if pin.len() != 6 || !pin.chars().all(|c| c.is_ascii_digit()) {
        return Err("Pairing PIN must be 6 ASCII digits.".to_string());
    }
    let serial = ensure_tv_adb_serial_blocking()
        .ok_or_else(|| "No reachable Android TV ADB endpoint found.".to_string())?;
    let port_str = ws_port.to_string();
    let output = Command::new("adb")
        .args([
            "-s",
            &serial,
            "shell",
            "am",
            "start",
            "-n",
            "com.ecosystem.client/.MainActivity",
            "--es",
            "ecosystem_pair_host",
            pc_ip,
            "--ei",
            "ecosystem_pair_port",
            &port_str,
            "--es",
            "ecosystem_pair_pin",
            pin,
        ])
        .output()
        .map_err(|e| format!("Failed to run adb pair launch: {}", e))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("adb pair launch failed: {}", stderr.trim()));
    }
    Ok(serial)
}

static DEX_TMP_PATH: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
static TCP_FAST_INPUT_CHILDREN: OnceLock<Mutex<HashMap<String, Child>>> = OnceLock::new();
static TCP_DEPLOY_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn ensure_dex_on_device(serial: &str) -> bool {
    let tmp_opt = DEX_TMP_PATH.get_or_init(|| {
        let dex_sig = crate::clipboard_watcher::sha256_hex(FAST_INPUT_DEX);
        let path = std::env::temp_dir()
            .join(format!("ecosystem_fast_input_{}.dex", &dex_sig[..12]));
        if std::fs::write(&path, FAST_INPUT_DEX).is_ok() {
            Some(path)
        } else {
            None
        }
    });
    let Some(ref tmp_path) = *tmp_opt else {
        return false;
    };
    let Some(tmp_str) = tmp_path.to_str() else {
        return false;
    };
    Command::new("adb")
        .args(["-s", serial, "push", tmp_str, "/data/local/tmp/fast_input.dex"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn ensure_device_tcp_fast_input(serial: &str) {
    let serial_owned = serial.to_string();
    let dex_sig = crate::clipboard_watcher::sha256_hex(FAST_INPUT_DEX);
    let _ = std::thread::Builder::new()
        .name("ecosystem-fastinput-tcp".to_string())
        .spawn(move || {
            let _deploy_guard = TCP_DEPLOY_LOCK
                .get_or_init(|| Mutex::new(()))
                .lock()
                .ok();
            let token_file = "/sdcard/Android/data/com.ecosystem.client/files/fast_input.token";
            let stamp_file = "/data/local/tmp/fast_input.sha256";
            let check_cmd = format!(
                "test -s '{0}' && [ \"$(cat '{1}' 2>/dev/null)\" = '{2}' ] && (ss -tln 2>/dev/null || netstat -tln 2>/dev/null) | grep -q ':8905 '",
                token_file, stamp_file, dex_sig
            );
            let already_ok = Command::new("adb")
                .args(["-s", &serial_owned, "shell", &check_cmd])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if already_ok {
                return;
            }
            let has_token = Command::new("adb")
                .args([
                    "-s",
                    &serial_owned,
                    "shell",
                    "test",
                    "-s",
                    token_file,
                ])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if !has_token {
                return;
            }
            if !ensure_dex_on_device(&serial_owned) {
                return;
            }
            if let Some(map) = TCP_FAST_INPUT_CHILDREN.get() {
                if let Ok(mut guard) = map.lock() {
                    if let Some(mut old) = guard.remove(&serial_owned) {
                        let _ = old.kill();
                        let _ = old.wait();
                    }
                }
            }
            let prep_cmd = format!(
                "pkill -f '[F]astInputDaemon --tcp' 2>/dev/null || true; sleep 0.2; printf '%s\\n' '{}' > '{}'",
                dex_sig, stamp_file
            );
            let _ = Command::new("adb")
                .args(["-s", &serial_owned, "shell", &prep_cmd])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();

            let setsid_cmd = format!(
                "setsid sh -c 'CLASSPATH=/data/local/tmp/fast_input.dex app_process / FastInputDaemon --tcp 8905 --token-file {0}' </dev/null >/dev/null 2>&1 & sleep 0.7",
                token_file
            );
            let _ = Command::new("adb")
                .args(["-s", &serial_owned, "shell", &setsid_cmd])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();

            let port_listen_cmd = "(ss -tln 2>/dev/null || netstat -tln 2>/dev/null) | grep -q ':8905 '";
            let persisted_detached = Command::new("adb")
                .args(["-s", &serial_owned, "shell", port_listen_cmd])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if persisted_detached {
                println!(
                    "[Ecosystem][FastInput] TCP :8905 daemon READY (detached) on {}",
                    serial_owned
                );
                return;
            }

            let child_res = Command::new("adb")
                .args([
                    "-s",
                    &serial_owned,
                    "shell",
                    "CLASSPATH=/data/local/tmp/fast_input.dex",
                    "app_process",
                    "/",
                    "FastInputDaemon",
                    "--tcp",
                    "8905",
                    "--token-file",
                    token_file,
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            if let Ok(child) = child_res {
                let map = TCP_FAST_INPUT_CHILDREN.get_or_init(|| Mutex::new(HashMap::new()));
                if let Ok(mut guard) = map.lock() {
                    guard.insert(serial_owned.clone(), child);
                }
                std::thread::sleep(Duration::from_millis(500));
                println!(
                    "[Ecosystem][FastInput] TCP :8905 daemon READY (persistent adb) on {}",
                    serial_owned
                );
            }
        });
}

fn open_fast_input_session(target: DeviceTarget) -> Option<(String, Child, ChildStdin)> {
    let serial = find_serial_for_target(target)?;
    if !ensure_dex_on_device(&serial) {
        return None;
    }
    ensure_device_tcp_fast_input(&serial);

    let mut child = Command::new("adb")
        .args([
            "-s",
            &serial,
            "shell",
            "CLASSPATH=/data/local/tmp/fast_input.dex",
            "app_process",
            "/",
            "FastInputDaemon",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let stdout = child.stdout.take()?;
    let mut reader = BufReader::new(stdout);
    let mut ready_line = String::new();
    let _ = reader.read_line(&mut ready_line);
    if !ready_line.trim().contains("READY") {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }

    let stdin = child.stdin.take()?;
    println!(
        "[Ecosystem][FastInput] Persistent ~2ms {:?} injector READY on {}",
        target, serial
    );
    Some((serial, child, stdin))
}

/// Launches a native 60fps `scrcpy` mirror + mouse/keyboard control window for Phone or Android TV.
pub fn launch_scrcpy_mirror(target: DeviceTarget) -> Result<String, String> {
    let serial = find_serial_for_target(target)
        .ok_or_else(|| format!("No connected {:?} ADB device found", target))?;
    let title = match target {
        DeviceTarget::Phone => "Ecosystem • Pixel Phone Live Control",
        DeviceTarget::Tv => "Ecosystem • Android TV Live Control",
    };

    Command::new("scrcpy")
        .args([
            "-s",
            &serial,
            "--window-title",
            title,
            "--max-size",
            "1080",
            "--video-bit-rate",
            "8M",
            "--max-fps",
            "60",
            "--no-audio",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed to start scrcpy: {}", e))?;

    Ok(format!("Opened 60fps live mirror for {}", serial))
}

/// Captures an on-demand PNG snapshot (`data:image/png;base64,...`) from Phone or Android TV.
pub fn capture_screen_data_url(target: DeviceTarget) -> Result<String, String> {
    let serial = find_serial_for_target(target)
        .ok_or_else(|| format!("No connected {:?} ADB device found", target))?;
    let output = Command::new("adb")
        .args(["-s", &serial, "exec-out", "screencap", "-p"])
        .output()
        .map_err(|e| format!("screencap failed: {}", e))?;
    if !output.status.success() || output.stdout.is_empty() {
        return Err("Empty screencap output".to_string());
    }
    Ok(format!(
        "data:image/png;base64,{}",
        BASE64.encode(&output.stdout)
    ))
}

/// Pushes a local PC file straight to `/sdcard/Download/Ecosystem/<filename>` on Phone or Android TV
/// at full LAN ADB speed (30-65 MB/s) and refreshes Android MediaStore so it appears immediately.
pub fn push_file_to_device(target: DeviceTarget, local_path: &str) -> Result<String, String> {
    let path = std::path::Path::new(local_path);
    if !path.is_file() {
        return Err(format!("File not found: {}", local_path));
    }
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "Invalid filename".to_string())?;
    let serial = find_serial_for_target(target)
        .ok_or_else(|| format!("No connected {:?} ADB device found", target))?;

    let remote_dir = "/sdcard/Download/Ecosystem";
    let remote_path = format!("{}/{}", remote_dir, filename);

    let _ = Command::new("adb")
        .args(["-s", &serial, "shell", "mkdir", "-p", remote_dir])
        .status();

    let output = Command::new("adb")
        .args(["-s", &serial, "push", local_path, &remote_path])
        .output()
        .map_err(|e| format!("adb push failed: {}", e))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("adb push error: {}", stderr.trim()));
    }

    // Trigger Android MediaStore scan so images/videos appear right away in Gallery/Files
    let _ = Command::new("adb")
        .args([
            "-s",
            &serial,
            "shell",
            "am",
            "broadcast",
            "-a",
            "android.intent.action.MEDIA_SCANNER_SCAN_FILE",
            "-d",
            &format!("file://{}", remote_path),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();

    println!(
        "[Ecosystem][Files] Sent '{}' -> {:?} ({})",
        filename, target, remote_path
    );
    Ok(format!("Sent '{}' to {:?} ({})", filename, target, remote_path))
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TvMediaStateInfo {
    pub target: String,
    pub player: String,
    pub package_name: Option<String>,
    pub status: String,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub volume: Option<f32>,
    pub volume_index: Option<u32>,
    pub volume_max: Option<u32>,
    pub muted: bool,
    pub position_ms: Option<u64>,
    pub duration_ms: Option<u64>,
    pub can_seek: bool,
    pub url: Option<String>,
    pub can_next: bool,
    pub can_prev: bool,
}

pub fn friendly_tv_app_name(pkg: &str) -> String {
    match pkg.trim() {
        "com.google.android.youtube.tv"
        | "com.google.android.youtube"
        | "com.liskovsoft.smarttubetv"
        | "app.rvx.android.youtube" => "YouTube".to_string(),
        "com.google.android.apps.youtube.music" => "YouTube Music".to_string(),
        "com.netflix.ninja" | "com.netflix.mediaclient" => "Netflix".to_string(),
        "com.spotify.tv.android" | "com.spotify.music" => "Spotify".to_string(),
        "com.stremio.one" | "com.stremio" => "Stremio".to_string(),
        "com.amazon.amazonvideo.livingroom" => "Prime Video".to_string(),
        "net.mbc.shahidTV" | "net.mbc.shahid" => "Shahid".to_string(),
        "com.iptvsmartflixplayer" => "SmartFlix".to_string(),
        "com.ytv.pronew" => "YTV Pro".to_string(),
        "com.plexapp.android" => "Plex".to_string(),
        "org.xbmc.kodi" => "Kodi".to_string(),
        "org.videolan.vlc" => "VLC".to_string(),
        "com.disney.disneyplus" => "Disney+".to_string(),
        "tv.twitch.android.app" | "tv.twitch.android.viewer" => "Twitch".to_string(),
        other => {
            let tail = other
                .rsplit('.')
                .find(|seg| !seg.is_empty() && *seg != "android" && *seg != "tv")
                .or_else(|| other.rsplit('.').next())
                .unwrap_or("Android TV");
            let mut chars = tail.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().to_string() + chars.as_str(),
                None => "Android TV".to_string(),
            }
        }
    }
}

pub fn parse_audio_stream_music(dumpsys_audio: &str) -> Option<(u32, u32, bool)> {
    let mut in_music = false;
    let mut muted = false;
    let mut max_vol: Option<u32> = None;
    let mut vol_idx: Option<u32> = None;

    for raw in dumpsys_audio.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with("- STREAM_MUSIC:") {
            in_music = true;
            continue;
        }
        if in_music && trimmed.starts_with("- STREAM_") {
            break;
        }
        if !in_music {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("Muted:") {
            muted = rest.trim().eq_ignore_ascii_case("true");
        } else if let Some(rest) = trimmed.strip_prefix("Max:") {
            max_vol = rest.trim().parse::<u32>().ok();
        } else if let Some(rest) = trimmed.strip_prefix("streamVolume:") {
            vol_idx = rest.trim().parse::<u32>().ok();
        } else if vol_idx.is_none() && trimmed.starts_with("Current:") {
            if let Some(seg) = trimmed.split("): ").nth(1) {
                let num = seg.split(',').next().unwrap_or("").trim();
                vol_idx = num.parse::<u32>().ok();
            }
        }
    }

    if vol_idx.is_some() || max_vol.is_some() {
        let max_v = max_vol.unwrap_or(100).max(1);
        let idx = vol_idx.unwrap_or(0).min(max_v);
        Some((idx, max_v, muted))
    } else {
        None
    }
}

pub fn parse_metadata_description(desc: &str) -> (String, Option<String>, Option<String>) {
    let trimmed = desc.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return (String::new(), None, None);
    }

    let clean_opt = |s: &str| -> Option<String> {
        let t = s.trim();
        if t.is_empty() || t == "null" {
            None
        } else {
            Some(t.to_string())
        }
    };

    // Android formats MediaDescription as "<title>, <artist/subtitle>, <album>" where title may contain commas.
    let parts: Vec<&str> = trimmed.rsplitn(3, ", ").collect();
    match parts.len() {
        3 => (
            parts[2].trim().to_string(),
            clean_opt(parts[1]),
            clean_opt(parts[0]),
        ),
        2 => (parts[1].trim().to_string(), clean_opt(parts[0]), None),
        _ => (trimmed.to_string(), None, None),
    }
}

#[derive(Debug, Default)]
struct ParsedMediaSession {
    package: String,
    active: bool,
    status_code: i32,
    position_ms: Option<u64>,
    speed: f64,
    updated_ms: Option<u64>,
    actions: u64,
    description: Option<String>,
}

fn extract_int_field(line: &str, key: &str) -> Option<i64> {
    let idx = line.find(key)?;
    let rest = &line[idx + key.len()..];
    let num: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '-')
        .collect();
    num.parse::<i64>().ok()
}

fn extract_float_field(line: &str, key: &str) -> Option<f64> {
    let idx = line.find(key)?;
    let rest = &line[idx + key.len()..];
    let num: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
        .collect();
    num.parse::<f64>().ok()
}

pub fn parse_tv_media_session(
    dumpsys_media: &str,
    dumpsys_audio: Option<&str>,
) -> Option<TvMediaStateInfo> {
    parse_tv_media_session_with_uptime(dumpsys_media, dumpsys_audio, None)
}

pub fn parse_tv_media_session_with_uptime(
    dumpsys_media: &str,
    dumpsys_audio: Option<&str>,
    now_uptime_ms: Option<u64>,
) -> Option<TvMediaStateInfo> {
    let audio = dumpsys_audio.and_then(parse_audio_stream_music);
    let mut in_stack = false;
    let mut sessions: Vec<ParsedMediaSession> = Vec::new();
    let mut current: Option<ParsedMediaSession> = None;

    for raw in dumpsys_media.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with("Sessions Stack") {
            in_stack = true;
            continue;
        }
        if !in_stack {
            continue;
        }
        if !raw.is_empty() && !raw.starts_with(' ') && !raw.starts_with('\t') {
            break;
        }
        if let Some(pkg) = trimmed.strip_prefix("package=") {
            if let Some(prev) = current.take() {
                sessions.push(prev);
            }
            current = Some(ParsedMediaSession {
                package: pkg.trim().to_string(),
                ..Default::default()
            });
            continue;
        }
        let Some(ref mut sess) = current else {
            continue;
        };
        if let Some(act) = trimmed.strip_prefix("active=") {
            sess.active = act.trim().eq_ignore_ascii_case("true");
        } else if let Some(pb) = trimmed.strip_prefix("state=PlaybackState {") {
            if let Some(code) = extract_int_field(pb, "state=") {
                sess.status_code = code as i32;
            }
            if let Some(pos) = extract_int_field(pb, "position=") {
                if pos >= 0 {
                    sess.position_ms = Some(pos as u64);
                }
            }
            if let Some(spd) = extract_float_field(pb, "speed=") {
                if spd.is_finite() && spd >= 0.0 {
                    sess.speed = spd;
                }
            }
            if let Some(upd) = extract_int_field(pb, "updated=") {
                if upd > 0 {
                    sess.updated_ms = Some(upd as u64);
                }
            }
            if let Some(acts) = extract_int_field(pb, "actions=") {
                if acts >= 0 {
                    sess.actions = acts as u64;
                }
            }
        } else if trimmed.starts_with("metadata:") {
            if let Some(idx) = trimmed.find("description=") {
                let d = trimmed[idx + "description=".len()..].trim();
                if d != "null" && !d.is_empty() {
                    sess.description = Some(d.to_string());
                }
            }
        }
    }
    if let Some(last) = current.take() {
        sessions.push(last);
    }

    let status_from_code = |code: i32| -> &'static str {
        match code {
            3 | 6 => "playing", // STATE_PLAYING or STATE_BUFFERING
            2 => "paused",      // STATE_PAUSED
            _ => "stopped",
        }
    };

    let best = sessions
        .into_iter()
        .filter(|s| {
            let st = status_from_code(s.status_code);
            st == "playing" || st == "paused" || (s.active && s.description.is_some())
        })
        .max_by_key(|s| {
            let st = status_from_code(s.status_code);
            let mut score: i32 = 0;
            if st == "playing" {
                score += 100;
            } else if st == "paused" {
                score += 60;
            }
            if s.active {
                score += 20;
            }
            if s.description.is_some() {
                score += 10;
            }
            score
        });

    let (vol, vol_idx, vol_max, muted) = match audio {
        Some((idx, max_v, m)) => (
            Some((idx as f32 / max_v as f32).clamp(0.0, 1.0)),
            Some(idx),
            Some(max_v),
            m,
        ),
        None => (None, None, None, false),
    };

    if let Some(sess) = best {
        let status = status_from_code(sess.status_code).to_string();
        let player = friendly_tv_app_name(&sess.package);
        let (parsed_title, artist, album) = sess
            .description
            .as_deref()
            .map(parse_metadata_description)
            .unwrap_or_else(|| (String::new(), None, None));
        let title = if parsed_title.is_empty() {
            format!("{} on TV", player)
        } else {
            parsed_title
        };
        // Android PlaybackState bitmask: ACTION_SKIP_TO_PREVIOUS = 16, ACTION_SKIP_TO_NEXT = 32, ACTION_SEEK_TO = 256.
        let can_prev = sess.actions == 0 || (sess.actions & 16) != 0 || (sess.actions & 8) != 0;
        let can_next = sess.actions == 0 || (sess.actions & 32) != 0 || (sess.actions & 64) != 0;
        let can_seek = (sess.actions & 256) != 0;

        let live_position_ms = match (sess.position_ms, sess.updated_ms, now_uptime_ms) {
            (Some(base), Some(updated), Some(now_ms))
                if status == "playing" && now_ms >= updated && (now_ms - updated) < 12 * 3600 * 1000 =>
            {
                let spd = if sess.speed > 0.0 { sess.speed } else { 1.0 };
                Some(base.saturating_add(((now_ms - updated) as f64 * spd).round() as u64))
            }
            (base, _, _) => base,
        };

        return Some(TvMediaStateInfo {
            target: "tv".to_string(),
            player,
            package_name: if sess.package.is_empty() {
                None
            } else {
                Some(sess.package)
            },
            status,
            title,
            artist,
            album,
            volume: vol,
            volume_index: vol_idx,
            volume_max: vol_max,
            muted,
            position_ms: live_position_ms,
            duration_ms: None,
            can_seek,
            url: None,
            can_next,
            can_prev,
        });
    }

    if audio.is_some() {
        return Some(TvMediaStateInfo {
            target: "tv".to_string(),
            player: "Android TV".to_string(),
            package_name: None,
            status: "stopped".to_string(),
            title: String::new(),
            artist: None,
            album: None,
            volume: vol,
            volume_index: vol_idx,
            volume_max: vol_max,
            muted,
            position_ms: None,
            duration_ms: None,
            can_seek: false,
            url: None,
            can_next: false,
            can_prev: false,
        });
    }

    None
}

fn query_tv_state_and_voice_blocking() -> (Option<TvMediaStateInfo>, bool) {
    let Some(serial) = find_serial_for_target(DeviceTarget::Tv) else {
        return (None, false);
    };
    let Ok(output) = Command::new("adb")
        .args([
            "-s",
            &serial,
            "shell",
            "dumpsys media_session; echo '===ECOSYSTEM_AUDIO==='; dumpsys audio | grep -A 10 'STREAM_MUSIC:'; echo '===ECOSYSTEM_UPTIME==='; cat /proc/uptime; echo '===ECOSYSTEM_VOICE==='; dumpsys window | grep -E 'mCurrentFocus' | head -n 2; dumpsys audio | grep -A 8 'RecordActivityMonitor'",
        ])
        .output()
    else {
        return (None, false);
    };
    if !output.status.success() {
        return (None, false);
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let (before_voice, voice_part) = match stdout.split_once("===ECOSYSTEM_VOICE===") {
        Some((ma, v)) => (ma, v),
        None => (stdout.as_ref(), ""),
    };
    let (media_and_audio, now_uptime_ms) = match before_voice.split_once("===ECOSYSTEM_UPTIME===") {
        Some((ma, up)) => {
            let ms = up
                .split_whitespace()
                .next()
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite() && *v > 0.0)
                .map(|v| (v * 1000.0).round() as u64);
            (ma, ms)
        }
        None => (before_voice, None),
    };
    let (media_part, audio_part) = match media_and_audio.split_once("===ECOSYSTEM_AUDIO===") {
        Some((m, a)) => (m, Some(a)),
        None => (media_and_audio, None),
    };
    let media = parse_tv_media_session_with_uptime(media_part, audio_part, now_uptime_ms);
    let voice_active = tv_voice::detect_tv_voice_prompt_active(voice_part, voice_part);
    (media, voice_active)
}

/// Opens a validated `http://` or `https://` URL on the connected Android TV via ADB.
pub fn open_url_on_tv(url: &str) -> Result<(), String> {
    if !crate::desktop_notify::is_safe_web_url(url) {
        return Err("Only http:// and https:// URLs are allowed".to_string());
    }
    let serial = find_serial_for_target(DeviceTarget::Tv)
        .ok_or_else(|| "Android TV not reachable via ADB".to_string())?;
    let cmd = format!(
        "am start -a android.intent.action.VIEW -d {}",
        tv_voice::shell_single_quote(url)
    );
    let out = Command::new("adb")
        .args(["-s", &serial, "shell", &cmd])
        .output()
        .map_err(|e| format!("ADB launch failed: {}", e))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "ADB open URL failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

pub fn query_tv_media_blocking() -> Option<TvMediaStateInfo> {
    query_tv_state_and_voice_blocking().0
}

fn query_tv_focus_and_ime(serial: &str) -> (String, bool) {
    let Ok(out) = Command::new("adb")
        .args([
            "-s",
            serial,
            "shell",
            "dumpsys window | grep mCurrentFocus | head -n 2; echo '===IME==='; dumpsys input_method | grep mInputShown | head -n 2",
        ])
        .output()
    else {
        return (String::new(), false);
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    let (win, ime) = stdout.split_once("===IME===").unwrap_or((stdout.as_ref(), ""));
    let input_shown = ime.contains("mInputShown=true");
    (win.trim().to_string(), input_shown)
}

/// Executes a voice search query on Android TV using context-aware app deep links or Katniss global search.
pub fn execute_tv_voice_search(
    query: &str,
    app_hint: Option<&str>,
    adb_tx: &mpsc::UnboundedSender<DeviceCommand>,
) -> Result<String, String> {
    let serial = find_serial_for_target(DeviceTarget::Tv)
        .ok_or_else(|| "Android TV is not connected over ADB".to_string())?;
    let (focus_str, input_shown) = query_tv_focus_and_ime(&serial);
    let hint_or_focus = app_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&focus_str);

    let plan = tv_voice::build_tv_search_plan(hint_or_focus, input_shown, query);
    match plan {
        TvSearchAction::FastInputTypeAndEnter(text) => {
            let _ = adb_tx.send(DeviceCommand::Text {
                target: DeviceTarget::Tv,
                text: text.clone(),
            });
            std::thread::sleep(Duration::from_millis(90));
            let _ = adb_tx.send(DeviceCommand::KeyCode {
                target: DeviceTarget::Tv,
                code: 66, // KEYCODE_ENTER
            });
            Ok(format!("Typed voice query into TV search box: {}", text))
        }
        TvSearchAction::ViewUrl { url, package } => {
            let cmd = format!(
                "am start -a android.intent.action.VIEW -d {} -p {}",
                tv_voice::shell_single_quote(&url),
                tv_voice::shell_single_quote(&package)
            );
            let out = Command::new("adb")
                .args(["-s", &serial, "shell", &cmd])
                .output()
                .map_err(|e| format!("ADB launch failed: {}", e))?;
            if out.status.success() {
                Ok(format!("Searched '{}' in {}", query, tv_adb_friendly_pkg(&package)))
            } else {
                Err(format!(
                    "TV app search failed: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ))
            }
        }
        TvSearchAction::ClipboardPasteAndEnter(q) => {
            let quoted = tv_voice::shell_single_quote(&q);
            let cmd = format!(
                "am start -a android.search.action.GLOBAL_SEARCH --es query {} -p com.google.android.katniss || am start -a com.google.android.googlequicksearchbox.GOOGLE_SEARCH --es query {} -p com.google.android.katniss",
                quoted, quoted
            );
            let _ = Command::new("adb").args(["-s", &serial, "shell", &cmd]).output();
            Ok(format!("Submitted voice search '{}' on TV", q))
        }
        TvSearchAction::KatnissGlobalSearch(q) => {
            let quoted = tv_voice::shell_single_quote(&q);
            let cmd = format!(
                "am start -a com.google.android.googlequicksearchbox.GOOGLE_SEARCH --es query {} -p com.google.android.katniss",
                quoted
            );
            let out = Command::new("adb")
                .args(["-s", &serial, "shell", &cmd])
                .output()
                .map_err(|e| format!("Katniss search failed: {}", e))?;
            if out.status.success() {
                Ok(format!("Searched Android TV for '{}'", q))
            } else {
                // Fallback to YouTube TV search if Katniss refuses the intent
                let yt_url = format!(
                    "https://www.youtube.com/results?search_query={}",
                    tv_voice::percent_encode_query(&q)
                );
                let yt_cmd = format!(
                    "am start -a android.intent.action.VIEW -d {} -p com.google.android.youtube.tv",
                    tv_voice::shell_single_quote(&yt_url)
                );
                let _ = Command::new("adb")
                    .args(["-s", &serial, "shell", &yt_cmd])
                    .output();
                Ok(format!("Searched YouTube on TV for '{}'", q))
            }
        }
    }
}

fn tv_adb_friendly_pkg(pkg: &str) -> String {
    friendly_tv_app_name(pkg)
}

pub fn control_tv_media(
    action: &str,
    volume: Option<f32>,
    position_ms: Option<u64>,
    adb_tx: &mpsc::UnboundedSender<DeviceCommand>,
    tv_media: &Arc<Mutex<Option<TvMediaStateInfo>>>,
) -> Result<(), String> {
    let keycode = match action {
        "play_pause" => Some(85),
        "play" => Some(126),
        "pause" => Some(127),
        "next" => Some(87),
        "previous" => Some(88),
        "stop" => Some(86),
        "rewind" => Some(89),
        "fast_forward" => Some(90),
        "seek" => {
            let target_ms =
                position_ms.ok_or_else(|| "Missing position_ms for seek".to_string())?;
            let current_ms = tv_media
                .lock()
                .ok()
                .and_then(|g| g.as_ref().and_then(|m| m.position_ms))
                .unwrap_or(0);
            if let Ok(mut guard) = tv_media.lock() {
                if let Some(ref mut cur) = *guard {
                    cur.position_ms = Some(target_ms);
                }
            }
            if target_ms >= current_ms {
                Some(90) // KEYCODE_MEDIA_FAST_FORWARD fallback when only ADB is connected
            } else {
                Some(89) // KEYCODE_MEDIA_REWIND
            }
        }
        "volume_up" => Some(24),
        "volume_down" => Some(25),
        "volume_mute" => Some(164),
        "set_volume" => {
            let max_v = tv_media
                .lock()
                .ok()
                .and_then(|g| g.as_ref().and_then(|m| m.volume_max))
                .unwrap_or(100)
                .max(1);
            let clamped = volume.unwrap_or(0.3).clamp(0.0, 1.0);
            let idx = (clamped * max_v as f32).round() as u32;
            spawn_oneshot_shell(
                DeviceTarget::Tv,
                format!("cmd media_session volume --show --stream 3 --set {}", idx),
            );
            if let Ok(mut guard) = tv_media.lock() {
                if let Some(ref mut cur) = *guard {
                    cur.volume_index = Some(idx);
                    cur.volume = Some((idx as f32 / max_v as f32).clamp(0.0, 1.0));
                }
            }
            return Ok(());
        }
        other => return Err(format!("Unsupported TV media_control action: {}", other)),
    };

    if let Some(code) = keycode {
        adb_tx
            .send(DeviceCommand::KeyCode {
                target: DeviceTarget::Tv,
                code,
            })
            .map_err(|e| format!("Failed to queue TV media command: {}", e))?;
    }
    Ok(())
}

#[derive(PartialEq)]
struct TvMediaBroadcastSig {
    player: String,
    package_name: Option<String>,
    status: String,
    title: String,
    artist: Option<String>,
    album: Option<String>,
    volume_index: Option<u32>,
    muted: bool,
    pos_bucket_5s: Option<u64>,
}

fn broadcast_sig(info: &TvMediaStateInfo) -> TvMediaBroadcastSig {
    TvMediaBroadcastSig {
        player: info.player.clone(),
        package_name: info.package_name.clone(),
        status: info.status.clone(),
        title: info.title.clone(),
        artist: info.artist.clone(),
        album: info.album.clone(),
        volume_index: info.volume_index,
        muted: info.muted,
        pos_bucket_5s: info.position_ms.map(|ms| ms / 5000),
    }
}

/// Event-driven Android TV `media_session` watcher (replaces legacy 2s ADB polling loop).
/// Performs a single startup sync, then refreshes when nudged by media/remote commands (volume changes
/// push in real time directly from Android TV's `LocalPeerServer` ContentObserver over WebSocket).
pub async fn start_tv_media_watcher(
    device_id: String,
    tv_media: Arc<Mutex<Option<TvMediaStateInfo>>>,
    tv_voice: Arc<TvVoiceManager>,
    pairing: Arc<PairingManager>,
    adb_tx: mpsc::UnboundedSender<DeviceCommand>,
    outbound_tx: broadcast::Sender<String>,
    refresh_notify: Arc<Notify>,
) {
    let mut last_sig: Option<TvMediaBroadcastSig> = None;
    let mut was_voice_prompt_active = false;
    let mut first_pass = true;

    loop {
        if !first_pass {
            let interval_secs = if tv_voice.should_auto_detect() { 2 } else { 5 };
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(interval_secs)) => {}
                _ = refresh_notify.notified() => {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            }
        }
        first_pass = false;

        let (queried, voice_prompt_active) =
            tokio::task::spawn_blocking(query_tv_state_and_voice_blocking)
                .await
                .unwrap_or((None, false));

        if voice_prompt_active && !was_voice_prompt_active && tv_voice.should_auto_detect() {
            let tv_mic_allowed = pairing.has_tv_mic_permission();
            println!("[Ecosystem][TVVoice] Detected TV voice search prompt -> listening on closest mic");
            tv_voice.start_session(
                device_id.clone(),
                None,
                None,
                "tv",
                tv_mic_allowed,
                outbound_tx.clone(),
                adb_tx.clone(),
            );
        }
        was_voice_prompt_active = voice_prompt_active;

        if let Ok(mut guard) = tv_media.lock() {
            *guard = queried.clone();
        }

        let next_sig = queried.as_ref().map(broadcast_sig);
        if next_sig == last_sig {
            continue;
        }
        last_sig = next_sig;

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
                target: Some("tv".to_string()),
                package_name: info.package_name,
                position_ms: info.position_ms,
                duration_ms: info.duration_ms,
                can_seek: Some(info.can_seek),
                url: info.url,
                muted: Some(info.muted),
            },
        );
        if let Ok(serialized) = serde_json::to_string(&envelope) {
            let _ = outbound_tx.send(serialized);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_arabic_youtube_session_and_volume() {
        let dumpsys_media = r#"MEDIA SESSION SERVICE (dumpsys media_session)

1 sessions listeners.
Global priority session is null
User Records:
UserRecord {userId=0, ...}
Media button session is com.google.android.youtube.tv/starboard (userId=0)
Sessions Stack - have 2 sessions:
  starboard com.google.android.youtube.tv/starboard (userId=0)
    ownerPid=15021, ownerUid=10063, userId=0
    package=com.google.android.youtube.tv
    launchIntent=null
    active=true
    flags=3
    rating type=0
    controllers: 1
    state=PlaybackState {state=3, position=2858814, buffered position=0, speed=1.0, updated=3002809340, actions=382, custom actions=[], active item id=-1, error=null}
    volumeType=1, controlType=2, max=0, current=0
    metadata: size=5, description=من شاب نايم فالزنقة لاقوى مهووس بالشخصية.. قصة غريبة وحزينة جدا, AniKaju, null
    queueTitle=null, size=0
  SpotifyService com.spotify.tv.android/SpotifyService (userId=0)
    ownerPid=9800, ownerUid=10070, userId=0
    package=com.spotify.tv.android
    active=false
    state=PlaybackState {state=0, position=0, actions=0}
    metadata: size=0, description=null
AudioPlaybackMonitor:
"#;
        let dumpsys_audio = r#"
- STREAM_MUSIC:
   Muted: false
   Muted Internally: false
   Min: 0
   Max: 100
   streamVolume:26
   Current: 2 (speaker): 26, 4 (headset): 10
"#;
        let info = parse_tv_media_session(dumpsys_media, Some(dumpsys_audio)).unwrap();
        assert_eq!(info.target, "tv");
        assert_eq!(info.player, "YouTube");
        assert_eq!(
            info.package_name.as_deref(),
            Some("com.google.android.youtube.tv")
        );
        assert_eq!(info.status, "playing");
        assert_eq!(
            info.title,
            "من شاب نايم فالزنقة لاقوى مهووس بالشخصية.. قصة غريبة وحزينة جدا"
        );
        assert_eq!(info.artist.as_deref(), Some("AniKaju"));
        assert_eq!(info.album, None);
        assert_eq!(info.position_ms, Some(2858814));
        assert_eq!(info.volume_index, Some(26));
        assert_eq!(info.volume_max, Some(100));
        assert!(!info.muted);
    }

    #[test]
    fn parses_paused_title_with_commas_and_muted_audio() {
        let dumpsys_media = r#"Sessions Stack - have 1 sessions:
  Netflix com.netflix.ninja/Netflix (userId=0)
    package=com.netflix.ninja
    active=true
    state=PlaybackState {state=2, position=45000, actions=55}
    metadata: size=4, description=Part 1, The Return, Netflix Original, Season 2
"#;
        let dumpsys_audio = "- STREAM_MUSIC:\n   Muted: true\n   Max: 100\n   streamVolume:42\n";
        let info = parse_tv_media_session(dumpsys_media, Some(dumpsys_audio)).unwrap();
        assert_eq!(info.player, "Netflix");
        assert_eq!(info.status, "paused");
        assert_eq!(info.title, "Part 1, The Return");
        assert_eq!(info.artist.as_deref(), Some("Netflix Original"));
        assert_eq!(info.album.as_deref(), Some("Season 2"));
        assert!(info.muted);
        assert_eq!(info.volume_index, Some(42));
    }

    #[test]
    fn idle_tv_still_reports_speaker_volume() {
        let dumpsys_media = r#"Sessions Stack - have 1 sessions:
  Spotify com.spotify.tv.android/Spotify (userId=0)
    package=com.spotify.tv.android
    active=false
    state=PlaybackState {state=0, position=0, actions=0}
    metadata: size=0, description=null
"#;
        let dumpsys_audio = "- STREAM_MUSIC:\n   Muted: false\n   Max: 100\n   streamVolume:15\n";
        let info = parse_tv_media_session(dumpsys_media, Some(dumpsys_audio)).unwrap();
        assert_eq!(info.status, "stopped");
        assert_eq!(info.volume_index, Some(15));
        assert!(!info.muted);
    }

    #[test]
    fn classifies_pixel_over_wireless_adb_as_phone_and_infiniton_as_tv() {
        assert_eq!(
            classify_adb_target("192.168.1.35:5555", "Pixel 9 Pro XL"),
            "phone"
        );
        assert_eq!(
            classify_adb_target("192.168.1.245:5555", "Infiniton 4K Android TV"),
            "tv"
        );
    }

    #[test]
    fn mouse_command_formatters_clamp_and_validate() {
        assert_eq!(
            format_mouse_move_command(12.5, -4.25).as_deref(),
            Some("mouse_move 12.50 -4.25\n")
        );
        assert_eq!(
            format_mouse_move_command(9999.0, -9999.0).as_deref(),
            Some("mouse_move 2000.00 -2000.00\n")
        );
        assert_eq!(format_mouse_move_command(f32::NAN, 1.0), None);
        assert_eq!(
            format_mouse_click_command("RIGHT", "down").as_deref(),
            Some("mouse_click right down\n")
        );
        assert_eq!(format_mouse_click_command("bad;btn", "click"), None);
        assert_eq!(format_mouse_click_command("left", "bad"), None);
        assert_eq!(
            format_mouse_scroll_command(-999.0, 999.0).as_deref(),
            Some("mouse_scroll -500.00 500.00\n")
        );
        assert_eq!(format_mouse_scroll_command(0.0, f32::INFINITY), None);
    }

    #[test]
    fn tcp_adb_endpoint_validation_and_persistence_work() {
        assert!(is_valid_tcp_adb_endpoint("192.168.1.245:5555"));
        assert!(!is_valid_tcp_adb_endpoint("127.0.0.1:5555"));
        assert!(!is_valid_tcp_adb_endpoint("0.0.0.0:5555"));
        assert!(!is_valid_tcp_adb_endpoint(
            "adb-48091FDAS00776-2iTftk._adb-tls-connect._tcp"
        ));
        assert!(!is_valid_tcp_adb_endpoint("192.168.1.245:0"));
        assert!(!is_valid_tcp_adb_endpoint("192.168.1.245:5555;rm -rf"));

        let tmp = std::env::temp_dir().join(format!(
            "eco_adb_hosts_test_{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&tmp);
        save_known_adb_hosts_to(
            &tmp,
            &[
                "192.168.1.245:5555".to_string(),
                "192.168.1.245:5555".to_string(),
                "invalid-serial".to_string(),
                "192.168.1.246:5555".to_string(),
            ],
        );
        let loaded = load_known_adb_hosts_from(&tmp);
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(
            loaded,
            vec![
                "192.168.1.245:5555".to_string(),
                "192.168.1.246:5555".to_string()
            ]
        );
    }

    #[test]
    fn parses_mdns_phone_endpoints_excluding_tv_and_prioritizing_tls() {
        let sample = "\
List of discovered mdns services
adb-7199F5D5DB\t_adb._tcp\t192.168.1.245:5555
adb-48091FDAS00776-2iTftk\t_adb._tcp\t192.168.1.35:5555
adb-48091FDAS00776-2iTftk\t_adb-tls-connect._tcp\t192.168.1.35:44183
adb-48091FDAS00776-2iTftk\t_adb-tls-connect._tcp\t192.168.1.35:44183
adb-bad\t_adb._tcp\t127.0.0.1:5555
";
        let excluded = vec!["192.168.1.245".to_string()];
        let eps = parse_mdns_phone_endpoints(sample, &excluded);
        assert_eq!(
            eps,
            vec![
                "192.168.1.35:44183".to_string(),
                "192.168.1.35:5555".to_string(),
            ]
        );
    }

    #[test]
    fn maps_delete_and_forward_delete_android_keycodes() {
        assert_eq!(tv_key_to_android_keycode("Backspace"), Some(67));
        assert_eq!(tv_key_to_android_keycode("Delete"), Some(67));
        assert_eq!(tv_key_to_android_keycode("ForwardDelete"), Some(112));
        assert_eq!(tv_key_to_android_keycode("Return"), Some(66));
    }

    #[test]
    fn extrapolates_live_position_and_detects_can_seek_from_playback_state() {
        let dumpsys = r#"MEDIA SESSION SERVICE (dumpsys media_session)
Sessions Stack - have 1 sessions:
  starboard com.google.android.youtube.tv/starboard (userId=0)
    package=com.google.android.youtube.tv
    active=true
    state=PlaybackState {state=3, position=10000, buffered position=0, speed=1.0, updated=100000, actions=382, custom actions=[], active item id=-1, error=null}
    metadata: size=5, description=Track, Artist, null
"#;
        let info = parse_tv_media_session_with_uptime(dumpsys, None, Some(125_000))
            .expect("parsed playing YouTube session");
        assert_eq!(info.position_ms, Some(35_000));
        assert!(info.can_seek);
    }
}
