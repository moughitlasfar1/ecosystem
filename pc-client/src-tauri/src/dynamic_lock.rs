//! Dynamic Lock: Bluetooth proximity + LAN heartbeat auto-lock for Linux/Wayland
//! (BlueZ via busctl/bluetoothctl + authenticated Ecosystem WebSocket heartbeat fallback).
//!
//! Uses a pure deterministic state machine (`DynamicLockMachine`) with configurable detection
//! mode (`bluetooth`, `lan_heartbeat`, `hybrid`), RSSI threshold, and grace period.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use crate::network_listener::ServiceState;

pub const DEFAULT_RSSI_THRESHOLD_DBM: i16 = -80;
pub const MIN_RSSI_THRESHOLD_DBM: i16 = -100;
pub const MAX_RSSI_THRESHOLD_DBM: i16 = -40;
pub const DEFAULT_GRACE_PERIOD_SECS: u64 = 30;
pub const MIN_GRACE_PERIOD_SECS: u64 = 5;
pub const MAX_GRACE_PERIOD_SECS: u64 = 300;
pub const POLL_INTERVAL_SECS: u64 = 3;
pub const BLE_SCAN_COOLDOWN_SECS: u64 = 15;
pub const LAN_HEARTBEAT_FRESHNESS_SECS: u64 = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectionMode {
    Bluetooth,
    LanHeartbeat,
    Hybrid,
}

impl Default for DetectionMode {
    fn default() -> Self {
        Self::Hybrid
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicLockConfig {
    pub enabled: bool,
    pub target_mac: Option<String>,
    pub rssi_threshold_dbm: i16,
    pub grace_period_secs: u64,
    #[serde(default)]
    pub detection_mode: DetectionMode,
}

impl Default for DynamicLockConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            target_mac: None,
            rssi_threshold_dbm: DEFAULT_RSSI_THRESHOLD_DBM,
            grace_period_secs: DEFAULT_GRACE_PERIOD_SECS,
            detection_mode: DetectionMode::Hybrid,
        }
    }
}

impl DynamicLockConfig {
    pub fn sanitized(mut self) -> Result<Self, String> {
        self.rssi_threshold_dbm = self
            .rssi_threshold_dbm
            .clamp(MIN_RSSI_THRESHOLD_DBM, MAX_RSSI_THRESHOLD_DBM);
        self.grace_period_secs = self
            .grace_period_secs
            .clamp(MIN_GRACE_PERIOD_SECS, MAX_GRACE_PERIOD_SECS);
        self.target_mac = match self.target_mac {
            Some(ref raw) if !raw.trim().is_empty() => {
                let norm = normalize_mac(raw)
                    .ok_or_else(|| format!("Invalid Bluetooth MAC address: {}", raw.trim()))?;
                Some(norm)
            }
            _ => None,
        };
        Ok(self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BtPairedDevice {
    pub mac: String,
    pub name: String,
    pub connected: bool,
    pub rssi_dbm: Option<i16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BtSample {
    pub paired: bool,
    pub trusted: bool,
    pub connected: bool,
    pub rssi_dbm: Option<i16>,
    pub ble_seen: bool,
}

#[derive(Debug, Clone, Default)]
pub struct PresenceSample {
    pub bt: BtSample,
    pub lan_alive: bool,
    pub lan_last_seen_ms: Option<u64>,
    pub lan_peer_name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockAction {
    None,
    LockNow,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicLockStatus {
    pub enabled: bool,
    pub detection_mode: DetectionMode,
    pub target_mac: Option<String>,
    pub target_name: Option<String>,
    /// "disabled" | "no_target" | "waiting_for_device" | "armed" | "countdown" | "locked" | "unsupported"
    pub state: String,
    pub connected: bool,
    pub rssi_dbm: Option<i16>,
    pub lan_alive: bool,
    pub lan_peer_name: Option<String>,
    pub bt_service_active: bool,
    pub bt_adapter_powered: bool,
    pub bt_paired: bool,
    pub bt_trusted: bool,
    pub bt_seen: bool,
    pub last_seen_ms: Option<u64>,
    pub diagnostic_note: String,
    pub rssi_threshold_dbm: i16,
    pub grace_period_secs: u64,
    pub grace_remaining_secs: Option<u64>,
    pub last_locked_at_ms: Option<u64>,
    pub bt_available: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Default)]
pub struct DynamicLockMachine {
    pub armed: bool,
    pub away_since: Option<Instant>,
    pub locked_until_return: bool,
    pub last_bt: BtSample,
    pub last_lan_alive: bool,
    pub last_bt_seen_ms: Option<u64>,
    pub last_lan_seen_ms: Option<u64>,
    pub last_seen_ms: Option<u64>,
    pub lan_peer_name: Option<String>,
    pub last_locked_at_ms: Option<u64>,
}

fn unix_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn bt_is_present(cfg: &DynamicLockConfig, bt: BtSample) -> bool {
    if bt.connected {
        bt.rssi_dbm
            .map(|r| r >= cfg.rssi_threshold_dbm)
            .unwrap_or(true)
    } else {
        // Android drops idle Classic BT connections; BLE RSSI keeps presence alive.
        bt.rssi_dbm
            .map(|r| r >= cfg.rssi_threshold_dbm)
            .unwrap_or(false)
    }
}

pub fn build_bt_diagnostic_note(
    mode: DetectionMode,
    target_mac: Option<&str>,
    bt_available: bool,
    bt_service_active: bool,
    bt_adapter_powered: bool,
    bt: BtSample,
    lan_alive: bool,
) -> String {
    if mode == DetectionMode::LanHeartbeat {
        return if lan_alive {
            "LAN heartbeat active (WebSocket ping/pong)".to_string()
        } else {
            "Waiting for authenticated phone WebSocket on LAN".to_string()
        };
    }
    if !bt_available {
        return if mode == DetectionMode::Hybrid {
            "BlueZ unavailable — using LAN heartbeat fallback".to_string()
        } else {
            "Bluetooth (BlueZ) unavailable".to_string()
        };
    }
    if !bt_service_active {
        return "Bluetooth inactive — run: sudo systemctl start bluetooth".to_string();
    }
    if !bt_adapter_powered {
        return "Adapter powered off — run: bluetoothctl power on".to_string();
    }
    let Some(mac) = target_mac else {
        return if mode == DetectionMode::Hybrid {
            "No BT device selected — using LAN heartbeat fallback".to_string()
        } else {
            "Select a paired Bluetooth phone".to_string()
        };
    };
    if !bt.paired {
        return format!(
            "Not paired ({}) — pair in Bluetooth settings or use Hybrid/LAN",
            mac
        );
    }
    if !bt.trusted {
        return format!("Paired but untrusted — run: bluetoothctl trust {}", mac);
    }
    if bt.connected {
        return match bt.rssi_dbm {
            Some(rssi) => format!("Classic BT connected · {} dBm", rssi),
            None => "Classic BT connected".to_string(),
        };
    }
    if bt.ble_seen {
        return match bt.rssi_dbm {
            Some(rssi) => format!("BLE seen (Classic BT idle) · {} dBm", rssi),
            None => "BLE seen (Classic BT idle)".to_string(),
        };
    }
    if mode == DetectionMode::Hybrid && lan_alive {
        "Classic BT idle (Android drops idle BT) — unlocked via LAN heartbeat".to_string()
    } else {
        "Paired & trusted, Classic BT idle — Android drops idle BT; BLE/Hybrid fallback active"
            .to_string()
    }
}

impl DynamicLockMachine {
    pub fn reset(&mut self) {
        self.armed = false;
        self.away_since = None;
        self.locked_until_return = false;
    }

    pub fn update_passive(&mut self, sample: &PresenceSample) {
        self.last_bt = sample.bt;
        self.last_lan_alive = sample.lan_alive;
        if let Some(name) = sample.lan_peer_name.clone() {
            self.lan_peer_name = Some(name);
        }
        if let Some(seen) = sample.lan_last_seen_ms {
            self.last_lan_seen_ms = Some(seen);
        } else if sample.lan_alive {
            self.last_lan_seen_ms = Some(unix_now_ms());
        }
        if sample.bt.connected || sample.bt.ble_seen {
            self.last_bt_seen_ms = Some(unix_now_ms());
        }
        self.last_seen_ms = match (self.last_bt_seen_ms, self.last_lan_seen_ms) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
    }

    pub fn evaluate(
        &mut self,
        cfg: &DynamicLockConfig,
        sample: PresenceSample,
        now: Instant,
    ) -> LockAction {
        self.update_passive(&sample);

        if !cfg.enabled {
            self.reset();
            return LockAction::None;
        }
        if cfg.detection_mode == DetectionMode::Bluetooth && cfg.target_mac.is_none() {
            self.reset();
            return LockAction::None;
        }

        let bt_present = cfg.target_mac.is_some() && bt_is_present(cfg, sample.bt);
        let is_present = match cfg.detection_mode {
            DetectionMode::Bluetooth => bt_present,
            DetectionMode::LanHeartbeat => sample.lan_alive,
            DetectionMode::Hybrid => bt_present || sample.lan_alive,
        };

        if is_present {
            self.armed = true;
            self.away_since = None;
            self.locked_until_return = false;
            return LockAction::None;
        }

        if !self.armed {
            return LockAction::None;
        }

        if self.locked_until_return {
            return LockAction::None;
        }

        let since = *self.away_since.get_or_insert(now);
        if now.saturating_duration_since(since) >= Duration::from_secs(cfg.grace_period_secs) {
            self.locked_until_return = true;
            self.away_since = None;
            self.last_locked_at_ms = Some(unix_now_ms());
            LockAction::LockNow
        } else {
            LockAction::None
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn snapshot(
        &self,
        cfg: &DynamicLockConfig,
        target_name: Option<String>,
        bt_available: bool,
        bt_service_active: bool,
        bt_adapter_powered: bool,
        now: Instant,
    ) -> DynamicLockStatus {
        let bt_unsupported = cfg.detection_mode == DetectionMode::Bluetooth && !bt_available;
        let (state, grace_remaining_secs, detail) = if bt_unsupported {
            (
                "unsupported".to_string(),
                None,
                "Bluetooth (BlueZ) unavailable".to_string(),
            )
        } else if !cfg.enabled {
            ("disabled".to_string(), None, "Off".to_string())
        } else if cfg.detection_mode == DetectionMode::Bluetooth && cfg.target_mac.is_none() {
            (
                "no_target".to_string(),
                None,
                "Select a paired phone".to_string(),
            )
        } else if self.locked_until_return {
            (
                "locked".to_string(),
                None,
                "Locked — waiting for phone to return".to_string(),
            )
        } else if !self.armed {
            let msg = match cfg.detection_mode {
                DetectionMode::LanHeartbeat => "Waiting for phone LAN heartbeat",
                DetectionMode::Hybrid => "Waiting for phone (BT or LAN)",
                DetectionMode::Bluetooth => "Waiting for initial Bluetooth / BLE signal",
            };
            ("waiting_for_device".to_string(), None, msg.to_string())
        } else if let Some(since) = self.away_since {
            let elapsed = now.saturating_duration_since(since);
            let grace = Duration::from_secs(cfg.grace_period_secs);
            let rem = grace.saturating_sub(elapsed).as_secs();
            let reason = match cfg.detection_mode {
                DetectionMode::LanHeartbeat => "LAN heartbeat lost",
                DetectionMode::Hybrid => "BT & LAN lost",
                DetectionMode::Bluetooth => {
                    if !self.last_bt.connected {
                        "Disconnected"
                    } else {
                        "Weak signal"
                    }
                }
            };
            (
                "countdown".to_string(),
                Some(rem),
                format!("{} — locking in {}s", reason, rem),
            )
        } else {
            let msg = match cfg.detection_mode {
                DetectionMode::LanHeartbeat => "Monitoring · LAN alive".to_string(),
                DetectionMode::Hybrid => {
                    let bt_ok = cfg.target_mac.is_some() && bt_is_present(cfg, self.last_bt);
                    match (bt_ok, self.last_lan_alive, self.last_bt.rssi_dbm) {
                        (true, true, Some(rssi)) => format!("Monitoring · BT {} dBm + LAN", rssi),
                        (true, true, None) => "Monitoring · BT + LAN".to_string(),
                        (true, false, Some(rssi)) => format!("Monitoring · BT {} dBm", rssi),
                        (true, false, None) => "Monitoring · BT".to_string(),
                        (false, true, _) => "Monitoring · LAN fallback".to_string(),
                        (false, false, _) => "Monitoring".to_string(),
                    }
                }
                DetectionMode::Bluetooth => {
                    if let Some(rssi) = self.last_bt.rssi_dbm {
                        format!("Monitoring · {} dBm", rssi)
                    } else {
                        "Monitoring · Connected".to_string()
                    }
                }
            };
            ("armed".to_string(), None, msg)
        };

        let diagnostic_note = build_bt_diagnostic_note(
            cfg.detection_mode,
            cfg.target_mac.as_deref(),
            bt_available,
            bt_service_active,
            bt_adapter_powered,
            self.last_bt,
            self.last_lan_alive,
        );

        DynamicLockStatus {
            enabled: cfg.enabled,
            detection_mode: cfg.detection_mode,
            target_mac: cfg.target_mac.clone(),
            target_name,
            state,
            connected: self.last_bt.connected,
            rssi_dbm: self.last_bt.rssi_dbm,
            lan_alive: self.last_lan_alive,
            lan_peer_name: self.lan_peer_name.clone(),
            bt_service_active,
            bt_adapter_powered,
            bt_paired: self.last_bt.paired,
            bt_trusted: self.last_bt.trusted,
            bt_seen: self.last_bt.ble_seen || self.last_bt.connected,
            last_seen_ms: self.last_seen_ms,
            diagnostic_note,
            rssi_threshold_dbm: cfg.rssi_threshold_dbm,
            grace_period_secs: cfg.grace_period_secs,
            grace_remaining_secs,
            last_locked_at_ms: self.last_locked_at_ms,
            bt_available,
            detail,
        }
    }
}

/// Validates and uppercases a standard 6-octet colon-separated Bluetooth MAC address.
pub fn normalize_mac(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let parts: Vec<&str> = trimmed.split(':').collect();
    if parts.len() != 6 {
        return None;
    }
    let mut out = Vec::with_capacity(6);
    for p in parts {
        if p.len() != 2 || !p.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        out.push(p.to_ascii_uppercase());
    }
    Some(out.join(":"))
}

pub fn mac_to_bluez_suffix(mac: &str) -> String {
    format!("dev_{}", mac.replace(':', "_"))
}

/// Parses `bluetoothctl devices Paired` output lines (`Device AA:BB:CC:DD:EE:FF Name`).
pub fn parse_paired_devices_output(stdout: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("Device ") else {
            continue;
        };
        let mut parts = rest.splitn(2, char::is_whitespace);
        let Some(mac_raw) = parts.next() else {
            continue;
        };
        let Some(mac) = normalize_mac(mac_raw) else {
            continue;
        };
        let name = parts
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&mac)
            .to_string();
        out.push((mac, name));
    }
    out
}

fn parse_rssi_value(raw: &str) -> Option<i16> {
    let v = raw.trim();
    if v.is_empty() || v == "-" {
        return None;
    }
    if let (Some(l), Some(r)) = (v.rfind('('), v.rfind(')')) {
        if l < r {
            if let Ok(parsed) = v[l + 1..r].trim().parse::<i16>() {
                return Some(parsed);
            }
        }
    }
    v.parse::<i16>().ok()
}

/// Parses `busctl introspect org.bluez <dev_path> org.bluez.Device1`.
pub fn parse_busctl_device_introspect(stdout: &str) -> BtSample {
    let mut sample = BtSample::default();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(".Connected") {
            let tokens: Vec<&str> = rest.split_whitespace().collect();
            if tokens.len() >= 3 && tokens[0] == "property" && tokens[1] == "b" {
                sample.connected = tokens[2] == "true";
            }
        } else if let Some(rest) = trimmed.strip_prefix(".Paired") {
            let tokens: Vec<&str> = rest.split_whitespace().collect();
            if tokens.len() >= 3 && tokens[0] == "property" && tokens[1] == "b" {
                sample.paired = tokens[2] == "true";
            }
        } else if let Some(rest) = trimmed.strip_prefix(".Trusted") {
            let tokens: Vec<&str> = rest.split_whitespace().collect();
            if tokens.len() >= 3 && tokens[0] == "property" && tokens[1] == "b" {
                sample.trusted = tokens[2] == "true";
            }
        } else if let Some(rest) = trimmed.strip_prefix(".RSSI") {
            let tokens: Vec<&str> = rest.split_whitespace().collect();
            if tokens.len() >= 3 && tokens[0] == "property" && tokens[1] == "n" {
                if let Some(val) = parse_rssi_value(tokens[2]) {
                    sample.rssi_dbm = Some(val);
                    sample.ble_seen = true;
                }
            }
        }
    }
    sample
}

/// Parses `bluetoothctl info <MAC>` output as a fallback to `busctl`.
pub fn parse_bluetoothctl_info(stdout: &str) -> BtSample {
    let mut sample = BtSample::default();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix("Connected:") {
            sample.connected = val.trim().eq_ignore_ascii_case("yes");
        } else if let Some(val) = trimmed.strip_prefix("Paired:") {
            sample.paired = val.trim().eq_ignore_ascii_case("yes");
        } else if let Some(val) = trimmed.strip_prefix("Trusted:") {
            sample.trusted = val.trim().eq_ignore_ascii_case("yes");
        } else if let Some(val) = trimmed.strip_prefix("RSSI:") {
            if let Some(parsed) = parse_rssi_value(val) {
                sample.rssi_dbm = Some(parsed);
                sample.ble_seen = true;
            }
        }
    }
    sample
}

/// Parses `bluetoothctl show` output to check whether the controller is powered on.
pub fn parse_bluetoothctl_show(stdout: &str) -> bool {
    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix("Powered:") {
            return val.trim().eq_ignore_ascii_case("yes");
        }
    }
    false
}

/// Parses `bluetoothctl --timeout 3 scan le` output for a matching device RSSI.
pub fn parse_ble_scan_rssi(stdout: &str, target_mac: &str) -> Option<i16> {
    let needle = target_mac.trim().to_ascii_uppercase();
    let mut last_rssi: Option<i16> = None;
    for line in stdout.lines() {
        let upper = line.to_ascii_uppercase();
        if !upper.contains(&needle) {
            continue;
        }
        if let Some(idx) = upper.find("RSSI:") {
            let after = &line[idx + 5..];
            if let Some(val) = parse_rssi_value(after) {
                last_rssi = Some(val);
            }
        }
    }
    last_rssi
}

pub fn dynamic_lock_config_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("ecosystem-pc").join("dynamic_lock.json")
}

pub fn load_config_from(path: &Path) -> DynamicLockConfig {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return DynamicLockConfig::default();
    };
    serde_json::from_str::<DynamicLockConfig>(&raw)
        .ok()
        .and_then(|c| c.sanitized().ok())
        .unwrap_or_default()
}

pub fn save_config_to(path: &Path, cfg: &DynamicLockConfig) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| e.to_string())
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use std::process::Command;

    pub fn bt_available() -> bool {
        Command::new("bluetoothctl")
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    pub fn bt_service_active() -> bool {
        if Command::new("systemctl")
            .args(["is-active", "--quiet", "bluetooth"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
        {
            return true;
        }
        Command::new("busctl")
            .args(["status", "org.bluez"])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    pub fn bt_adapter_powered() -> bool {
        Command::new("bluetoothctl")
            .arg("show")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| parse_bluetoothctl_show(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or(false)
    }

    fn discover_bluez_device_path(mac: &str) -> String {
        let suffix = mac_to_bluez_suffix(mac);
        let default_path = format!("/org/bluez/hci0/{}", suffix);
        if let Ok(out) = Command::new("busctl").args(["tree", "org.bluez"]).output() {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                for line in text.lines() {
                    if let Some(idx) = line.find("/org/bluez/") {
                        let candidate = line[idx..].trim();
                        if candidate.ends_with(&suffix) {
                            return candidate.to_string();
                        }
                    }
                }
            }
        }
        default_path
    }

    pub fn probe_bt_device(mac: &str) -> Option<BtSample> {
        let norm = normalize_mac(mac)?;
        let path = discover_bluez_device_path(&norm);
        if let Ok(out) = Command::new("busctl")
            .args(["introspect", "org.bluez", &path, "org.bluez.Device1"])
            .output()
        {
            if out.status.success() {
                let stdout = String::from_utf8_lossy(&out.stdout);
                let sample = parse_busctl_device_introspect(&stdout);
                if sample.paired || sample.connected || sample.rssi_dbm.is_some() {
                    return Some(sample);
                }
            }
        }
        let out = Command::new("bluetoothctl")
            .args(["info", &norm])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        Some(parse_bluetoothctl_info(&stdout))
    }

    pub fn probe_ble_rssi(mac: &str) -> Option<i16> {
        let norm = normalize_mac(mac)?;
        if let Ok(out) = Command::new("bluetoothctl")
            .args(["--timeout", "3", "scan", "le"])
            .output()
        {
            let stdout = String::from_utf8_lossy(&out.stdout);
            if let Some(rssi) = parse_ble_scan_rssi(&stdout, &norm) {
                return Some(rssi);
            }
        }
        probe_bt_device(&norm).and_then(|s| s.rssi_dbm)
    }

    pub fn list_paired_bt_devices() -> Vec<BtPairedDevice> {
        let raw_out = Command::new("bluetoothctl")
            .args(["devices", "Paired"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .or_else(|| {
                Command::new("bluetoothctl")
                    .arg("paired-devices")
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
            });
        let Some(out) = raw_out else {
            return Vec::new();
        };
        let stdout = String::from_utf8_lossy(&out.stdout);
        parse_paired_devices_output(&stdout)
            .into_iter()
            .map(|(mac, name)| {
                let sample = probe_bt_device(&mac).unwrap_or_default();
                BtPairedDevice {
                    mac,
                    name,
                    connected: sample.connected,
                    rssi_dbm: sample.rssi_dbm,
                }
            })
            .collect()
    }

    pub fn trigger_session_lock() -> Result<(), String> {
        let primary = Command::new("loginctl").arg("lock-session").status();
        if let Ok(status) = primary {
            if status.success() {
                return Ok(());
            }
        }
        let fallback = Command::new("loginctl")
            .arg("lock-sessions")
            .status()
            .map_err(|e| format!("Failed to invoke loginctl: {}", e))?;
        if fallback.success() {
            Ok(())
        } else {
            Err(format!("loginctl lock-sessions exited with {}", fallback))
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod platform {
    use super::*;

    pub fn bt_available() -> bool {
        false
    }

    pub fn bt_service_active() -> bool {
        false
    }

    pub fn bt_adapter_powered() -> bool {
        false
    }

    pub fn probe_bt_device(_mac: &str) -> Option<BtSample> {
        None
    }

    pub fn probe_ble_rssi(_mac: &str) -> Option<i16> {
        None
    }

    pub fn list_paired_bt_devices() -> Vec<BtPairedDevice> {
        Vec::new()
    }

    pub fn trigger_session_lock() -> Result<(), String> {
        Err("Dynamic Lock is currently supported on Linux (BlueZ + loginctl)".to_string())
    }
}

struct DynamicLockInner {
    config: DynamicLockConfig,
    machine: DynamicLockMachine,
    target_name: Option<String>,
    bt_available: bool,
    bt_service_active: bool,
    bt_adapter_powered: bool,
    last_diag_refresh: Option<Instant>,
    last_ble_scan: Option<Instant>,
}

pub struct DynamicLockManager {
    config_path: PathBuf,
    inner: Mutex<DynamicLockInner>,
    notify: Notify,
}

impl Default for DynamicLockManager {
    fn default() -> Self {
        Self::new()
    }
}

impl DynamicLockManager {
    pub fn new() -> Self {
        let config_path = dynamic_lock_config_path();
        let config = load_config_from(&config_path);
        let bt_available = platform::bt_available();
        let bt_service_active = bt_available && platform::bt_service_active();
        let bt_adapter_powered = bt_service_active && platform::bt_adapter_powered();
        Self {
            config_path,
            inner: Mutex::new(DynamicLockInner {
                config,
                machine: DynamicLockMachine::default(),
                target_name: None,
                bt_available,
                bt_service_active,
                bt_adapter_powered,
                last_diag_refresh: None,
                last_ble_scan: None,
            }),
            notify: Notify::new(),
        }
    }

    pub fn get_config(&self) -> DynamicLockConfig {
        self.inner
            .lock()
            .map(|g| g.config.clone())
            .unwrap_or_default()
    }

    pub fn set_config(&self, cfg: DynamicLockConfig) -> Result<DynamicLockConfig, String> {
        let sanitized = cfg.sanitized()?;
        save_config_to(&self.config_path, &sanitized)?;
        if let Ok(mut g) = self.inner.lock() {
            let mac_changed = g.config.target_mac != sanitized.target_mac;
            let mode_changed = g.config.detection_mode != sanitized.detection_mode;
            let disabled = !sanitized.enabled;
            g.config = sanitized.clone();
            if mac_changed {
                g.target_name = None;
                g.machine.last_bt = BtSample::default();
            }
            if disabled || mac_changed || mode_changed {
                g.machine.reset();
            }
            g.last_diag_refresh = None;
        }
        self.notify.notify_waiters();
        Ok(sanitized)
    }

    pub fn list_paired_devices(&self) -> Vec<BtPairedDevice> {
        let devices = platform::list_paired_bt_devices();
        if let Ok(mut g) = self.inner.lock() {
            if let Some(ref mac) = g.config.target_mac {
                if let Some(found) = devices.iter().find(|d| &d.mac == mac) {
                    g.target_name = Some(found.name.clone());
                }
            }
        }
        devices
    }

    pub fn trigger_test_lock(&self) -> Result<String, String> {
        platform::trigger_session_lock()?;
        Ok("Session lock triggered (loginctl)".to_string())
    }

    pub fn refresh_diagnostics(&self, service_state: &ServiceState) {
        let (enabled, mode, target_mac, should_refresh_bt) = match self.inner.lock() {
            Ok(g) => {
                let stale = g
                    .last_diag_refresh
                    .map(|t| t.elapsed() >= Duration::from_secs(5))
                    .unwrap_or(true);
                (
                    g.config.enabled,
                    g.config.detection_mode,
                    g.config.target_mac.clone(),
                    !enabled_watcher_active(&g.config) && stale,
                )
            }
            Err(_) => return,
        };

        let (lan_alive, lan_last_seen_ms, lan_peer_name) =
            service_state.phone_lan_heartbeat_snapshot(LAN_HEARTBEAT_FRESHNESS_SECS);

        let bt_probe = if should_refresh_bt && mode != DetectionMode::LanHeartbeat {
            let svc = platform::bt_service_active();
            let pwr = svc && platform::bt_adapter_powered();
            let sample = target_mac
                .as_deref()
                .and_then(platform::probe_bt_device)
                .unwrap_or_default();
            Some((svc, pwr, sample))
        } else {
            None
        };

        if let Ok(mut g) = self.inner.lock() {
            if let Some((svc, pwr, bt)) = bt_probe {
                g.bt_service_active = svc;
                g.bt_adapter_powered = pwr;
                g.last_diag_refresh = Some(Instant::now());
                let sample = PresenceSample {
                    bt,
                    lan_alive,
                    lan_last_seen_ms,
                    lan_peer_name,
                };
                if !enabled {
                    g.machine.update_passive(&sample);
                }
            } else {
                g.machine.last_lan_alive = lan_alive;
                if let Some(name) = lan_peer_name {
                    g.machine.lan_peer_name = Some(name);
                }
                if let Some(seen) = lan_last_seen_ms {
                    g.machine.last_lan_seen_ms = Some(seen);
                }
            }
        }
    }

    pub fn get_status_with_service(&self, service_state: &ServiceState) -> DynamicLockStatus {
        self.refresh_diagnostics(service_state);
        self.get_status()
    }

    pub fn get_status(&self) -> DynamicLockStatus {
        let now = Instant::now();
        let g = match self.inner.lock() {
            Ok(g) => g,
            Err(_) => {
                return DynamicLockStatus {
                    enabled: false,
                    detection_mode: DetectionMode::Hybrid,
                    target_mac: None,
                    target_name: None,
                    state: "unsupported".to_string(),
                    connected: false,
                    rssi_dbm: None,
                    lan_alive: false,
                    lan_peer_name: None,
                    bt_service_active: false,
                    bt_adapter_powered: false,
                    bt_paired: false,
                    bt_trusted: false,
                    bt_seen: false,
                    last_seen_ms: None,
                    diagnostic_note: "State lock poisoned".to_string(),
                    rssi_threshold_dbm: DEFAULT_RSSI_THRESHOLD_DBM,
                    grace_period_secs: DEFAULT_GRACE_PERIOD_SECS,
                    grace_remaining_secs: None,
                    last_locked_at_ms: None,
                    bt_available: false,
                    detail: "State lock poisoned".to_string(),
                };
            }
        };
        g.machine.snapshot(
            &g.config,
            g.target_name.clone(),
            g.bt_available,
            g.bt_service_active,
            g.bt_adapter_powered,
            now,
        )
    }

    pub fn start_watcher(self: Arc<Self>, service_state: Arc<ServiceState>) {
        tauri::async_runtime::spawn(async move {
            loop {
                let (cfg, bt_ok, allow_ble_scan) = match self.inner.lock() {
                    Ok(g) => {
                        let scan_ready = g
                            .last_ble_scan
                            .map(|t| t.elapsed() >= Duration::from_secs(BLE_SCAN_COOLDOWN_SECS))
                            .unwrap_or(true);
                        (g.config.clone(), g.bt_available, scan_ready)
                    }
                    Err(_) => break,
                };

                if !enabled_watcher_active(&cfg) {
                    self.notify.notified().await;
                    continue;
                }

                let (lan_alive, lan_last_seen_ms, lan_peer_name) =
                    service_state.phone_lan_heartbeat_snapshot(LAN_HEARTBEAT_FRESHNESS_SECS);

                let (bt_svc, bt_pwr, bt_sample, did_ble_scan) = if cfg.detection_mode
                    != DetectionMode::LanHeartbeat
                    && bt_ok
                {
                    let mac_opt = cfg.target_mac.clone();
                    tokio::task::spawn_blocking(move || {
                        let svc = platform::bt_service_active();
                        let pwr = svc && platform::bt_adapter_powered();
                        let mut sample = mac_opt
                            .as_deref()
                            .and_then(platform::probe_bt_device)
                            .unwrap_or_default();
                        let mut scanned = false;
                        if pwr
                            && allow_ble_scan
                            && sample.paired
                            && !sample.connected
                            && sample.rssi_dbm.is_none()
                        {
                            if let Some(ref mac) = mac_opt {
                                scanned = true;
                                if let Some(rssi) = platform::probe_ble_rssi(mac) {
                                    sample.rssi_dbm = Some(rssi);
                                    sample.ble_seen = true;
                                }
                            }
                        }
                        (svc, pwr, sample, scanned)
                    })
                    .await
                    .unwrap_or((false, false, BtSample::default(), false))
                } else {
                    (false, false, BtSample::default(), false)
                };

                let sample = PresenceSample {
                    bt: bt_sample,
                    lan_alive,
                    lan_last_seen_ms,
                    lan_peer_name,
                };

                let action = if let Ok(mut g) = self.inner.lock() {
                    if cfg.detection_mode != DetectionMode::LanHeartbeat {
                        g.bt_service_active = bt_svc;
                        g.bt_adapter_powered = bt_pwr;
                    }
                    if did_ble_scan {
                        g.last_ble_scan = Some(Instant::now());
                    }
                    if g.config.enabled && g.config.detection_mode == cfg.detection_mode {
                        let live_cfg = g.config.clone();
                        g.machine.evaluate(&live_cfg, sample, Instant::now())
                    } else {
                        LockAction::None
                    }
                } else {
                    LockAction::None
                };

                if action == LockAction::LockNow {
                    let _ = tokio::task::spawn_blocking(platform::trigger_session_lock).await;
                }

                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(POLL_INTERVAL_SECS)) => {}
                    _ = self.notify.notified() => {}
                }
            }
        });
    }
}

fn enabled_watcher_active(cfg: &DynamicLockConfig) -> bool {
    if !cfg.enabled {
        return false;
    }
    match cfg.detection_mode {
        DetectionMode::Bluetooth => cfg.target_mac.is_some(),
        DetectionMode::LanHeartbeat | DetectionMode::Hybrid => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_cfg(grace_secs: u64, mode: DetectionMode) -> DynamicLockConfig {
        DynamicLockConfig {
            enabled: true,
            target_mac: Some("C0:1C:6A:85:11:68".to_string()),
            rssi_threshold_dbm: -80,
            grace_period_secs: grace_secs,
            detection_mode: mode,
        }
    }

    fn bt_sample(connected: bool, rssi_dbm: Option<i16>) -> PresenceSample {
        PresenceSample {
            bt: BtSample {
                paired: true,
                trusted: true,
                connected,
                rssi_dbm,
                ble_seen: rssi_dbm.is_some(),
            },
            lan_alive: false,
            lan_last_seen_ms: None,
            lan_peer_name: None,
        }
    }

    #[test]
    fn brief_rssi_dip_and_recovery_does_not_lock() {
        let cfg = test_cfg(30, DetectionMode::Bluetooth);
        let mut m = DynamicLockMachine::default();
        let t0 = Instant::now();

        assert_eq!(m.evaluate(&cfg, bt_sample(true, Some(-62)), t0), LockAction::None);
        assert!(m.armed);

        assert_eq!(
            m.evaluate(&cfg, bt_sample(true, Some(-88)), t0 + Duration::from_secs(5)),
            LockAction::None
        );
        assert_eq!(
            m.evaluate(&cfg, bt_sample(true, Some(-90)), t0 + Duration::from_secs(20)),
            LockAction::None
        );
        let snap = m.snapshot(
            &cfg,
            Some("Pixel".to_string()),
            true,
            true,
            true,
            t0 + Duration::from_secs(20),
        );
        assert_eq!(snap.state, "countdown");
        assert_eq!(snap.grace_remaining_secs, Some(15));

        assert_eq!(
            m.evaluate(&cfg, bt_sample(true, Some(-68)), t0 + Duration::from_secs(25)),
            LockAction::None
        );
        assert!(m.away_since.is_none());
        assert!(!m.locked_until_return);
    }

    #[test]
    fn sustained_disconnect_locks_once_and_resets_on_reconnect() {
        let cfg = test_cfg(30, DetectionMode::Bluetooth);
        let mut m = DynamicLockMachine::default();
        let t0 = Instant::now();

        assert_eq!(m.evaluate(&cfg, bt_sample(true, None), t0), LockAction::None);
        assert_eq!(
            m.evaluate(&cfg, bt_sample(false, None), t0 + Duration::from_secs(10)),
            LockAction::None
        );
        assert_eq!(
            m.evaluate(&cfg, bt_sample(false, None), t0 + Duration::from_secs(40)),
            LockAction::LockNow
        );
        assert!(m.locked_until_return);
        assert_eq!(
            m.evaluate(&cfg, bt_sample(false, None), t0 + Duration::from_secs(90)),
            LockAction::None
        );
        assert_eq!(
            m.evaluate(&cfg, bt_sample(true, Some(-65)), t0 + Duration::from_secs(100)),
            LockAction::None
        );
        assert!(!m.locked_until_return);
        assert_eq!(
            m.evaluate(&cfg, bt_sample(false, None), t0 + Duration::from_secs(110)),
            LockAction::None
        );
        assert_eq!(
            m.evaluate(&cfg, bt_sample(false, None), t0 + Duration::from_secs(141)),
            LockAction::LockNow
        );
    }

    #[test]
    fn waiting_for_initial_connection_never_locks_prematurely() {
        let cfg = test_cfg(10, DetectionMode::Bluetooth);
        let mut m = DynamicLockMachine::default();
        let t0 = Instant::now();

        assert_eq!(m.evaluate(&cfg, bt_sample(false, None), t0), LockAction::None);
        assert_eq!(
            m.evaluate(&cfg, bt_sample(false, None), t0 + Duration::from_secs(60)),
            LockAction::None
        );
        assert_eq!(
            m.snapshot(&cfg, None, true, true, true, t0 + Duration::from_secs(60)).state,
            "waiting_for_device"
        );

        let mut off = cfg;
        off.enabled = false;
        m.armed = true;
        assert_eq!(
            m.evaluate(&off, bt_sample(false, None), t0 + Duration::from_secs(61)),
            LockAction::None
        );
        assert!(!m.armed);
    }

    #[test]
    fn hybrid_mode_stays_unlocked_when_bt_drops_but_lan_alive() {
        let cfg = test_cfg(20, DetectionMode::Hybrid);
        let mut m = DynamicLockMachine::default();
        let t0 = Instant::now();

        // Arms via LAN even while Classic BT is disconnected.
        let lan_only = PresenceSample {
            bt: BtSample {
                paired: true,
                trusted: true,
                connected: false,
                rssi_dbm: None,
                ble_seen: false,
            },
            lan_alive: true,
            lan_last_seen_ms: Some(1_000),
            lan_peer_name: Some("Pixel 9".to_string()),
        };
        assert_eq!(m.evaluate(&cfg, lan_only.clone(), t0), LockAction::None);
        assert!(m.armed);
        assert_eq!(
            m.evaluate(&cfg, lan_only, t0 + Duration::from_secs(60)),
            LockAction::None
        );

        // Both BT and LAN drop -> starts countdown, locks once after grace.
        let both_down = PresenceSample::default();
        assert_eq!(
            m.evaluate(&cfg, both_down.clone(), t0 + Duration::from_secs(70)),
            LockAction::None
        );
        assert_eq!(
            m.evaluate(&cfg, both_down, t0 + Duration::from_secs(91)),
            LockAction::LockNow
        );
    }

    #[test]
    fn lan_heartbeat_mode_works_without_bt_target_mac() {
        let cfg = DynamicLockConfig {
            enabled: true,
            target_mac: None,
            rssi_threshold_dbm: -80,
            grace_period_secs: 15,
            detection_mode: DetectionMode::LanHeartbeat,
        };
        let mut m = DynamicLockMachine::default();
        let t0 = Instant::now();

        let alive = PresenceSample {
            lan_alive: true,
            lan_peer_name: Some("Pixel 9".to_string()),
            ..Default::default()
        };
        assert_eq!(m.evaluate(&cfg, alive, t0), LockAction::None);
        assert!(m.armed);
        assert_eq!(
            m.snapshot(&cfg, None, false, false, false, t0).state,
            "armed"
        );

        assert_eq!(
            m.evaluate(&cfg, PresenceSample::default(), t0 + Duration::from_secs(5)),
            LockAction::None
        );
        assert_eq!(
            m.evaluate(&cfg, PresenceSample::default(), t0 + Duration::from_secs(21)),
            LockAction::LockNow
        );
    }

    #[test]
    fn ble_rssi_keeps_bluetooth_mode_unlocked_when_classic_bt_disconnected() {
        let cfg = test_cfg(15, DetectionMode::Bluetooth);
        let mut m = DynamicLockMachine::default();
        let t0 = Instant::now();

        assert_eq!(
            m.evaluate(&cfg, bt_sample(false, Some(-65)), t0),
            LockAction::None
        );
        assert!(m.armed);
        assert_eq!(
            m.evaluate(&cfg, bt_sample(false, Some(-72)), t0 + Duration::from_secs(30)),
            LockAction::None
        );
    }

    #[test]
    fn config_sanitizes_persists_and_defaults_legacy_json() {
        let raw = DynamicLockConfig {
            enabled: true,
            target_mac: Some("c0:1c:6a:85:11:68".to_string()),
            rssi_threshold_dbm: -140,
            grace_period_secs: 999,
            detection_mode: DetectionMode::LanHeartbeat,
        };
        let clean = raw.sanitized().expect("valid mac");
        assert_eq!(clean.target_mac.as_deref(), Some("C0:1C:6A:85:11:68"));
        assert_eq!(clean.rssi_threshold_dbm, MIN_RSSI_THRESHOLD_DBM);
        assert_eq!(clean.grace_period_secs, MAX_GRACE_PERIOD_SECS);
        assert_eq!(clean.detection_mode, DetectionMode::LanHeartbeat);

        let legacy: DynamicLockConfig = serde_json::from_str(
            r#"{"enabled":true,"target_mac":"C0:1C:6A:85:11:68","rssi_threshold_dbm":-80,"grace_period_secs":30}"#,
        )
        .expect("legacy config");
        assert_eq!(legacy.detection_mode, DetectionMode::Hybrid);

        let bad = DynamicLockConfig {
            enabled: true,
            target_mac: Some("not-a-mac".to_string()),
            rssi_threshold_dbm: -80,
            grace_period_secs: 30,
            detection_mode: DetectionMode::Hybrid,
        };
        assert!(bad.sanitized().is_err());

        let tmp = std::env::temp_dir().join(format!("ecosystem_dynlock_{}.json", std::process::id()));
        save_config_to(&tmp, &clean).expect("save");
        let loaded = load_config_from(&tmp);
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(loaded, clean);
    }

    #[test]
    fn bluez_parsers_parse_paired_trusted_powered_and_ble_scan_rssi() {
        assert_eq!(
            normalize_mac("c0:1c:6a:85:11:68").as_deref(),
            Some("C0:1C:6A:85:11:68")
        );
        assert_eq!(normalize_mac("C0:1C:6A:85:11"), None);
        assert_eq!(normalize_mac("ZZ:1C:6A:85:11:68"), None);

        let paired = parse_paired_devices_output(
            "Device C0:1C:6A:85:11:68 Pixel 9 Pro XL\nDevice 11:22:33:44:55:66 Buds\nJunk line\n",
        );
        assert_eq!(
            paired,
            vec![
                ("C0:1C:6A:85:11:68".to_string(), "Pixel 9 Pro XL".to_string()),
                ("11:22:33:44:55:66".to_string(), "Buds".to_string()),
            ]
        );

        let bus_on = parse_busctl_device_introspect(
            ".Paired property b true emits-change\n.Trusted property b true emits-change\n.Connected property b true emits-change\n.RSSI property n -67 emits-change\n",
        );
        assert_eq!(
            bus_on,
            BtSample {
                paired: true,
                trusted: true,
                connected: true,
                rssi_dbm: Some(-67),
                ble_seen: true,
            }
        );

        let bus_off = parse_busctl_device_introspect(
            ".Paired property b true emits-change\n.Trusted property b false emits-change\n.Connected property b false emits-change\n.RSSI property n - emits-change\n",
        );
        assert_eq!(
            bus_off,
            BtSample {
                paired: true,
                trusted: false,
                connected: false,
                rssi_dbm: None,
                ble_seen: false,
            }
        );

        let info = parse_bluetoothctl_info(
            "Device C0:1C:6A:85:11:68 (public)\n\tPaired: yes\n\tTrusted: yes\n\tConnected: yes\n\tRSSI: 0xffffffb6 (-74)\n",
        );
        assert_eq!(
            info,
            BtSample {
                paired: true,
                trusted: true,
                connected: true,
                rssi_dbm: Some(-74),
                ble_seen: true,
            }
        );

        assert!(parse_bluetoothctl_show("\tPowered: yes\n\tDiscoverable: no\n"));
        assert!(!parse_bluetoothctl_show("\tPowered: no\n"));

        let scan = "[CHG] Device 11:22:33:44:55:66 RSSI: -91\n[CHG] Device C0:1C:6A:85:11:68 RSSI: 0xffffffc2 (-62)\n";
        assert_eq!(parse_ble_scan_rssi(scan, "c0:1c:6a:85:11:68"), Some(-62));
        assert_eq!(parse_ble_scan_rssi(scan, "AA:BB:CC:DD:EE:FF"), None);
    }
}
