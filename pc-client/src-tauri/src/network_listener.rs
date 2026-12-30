use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Read, Write};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use arboard::Clipboard;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc, Notify, OwnedSemaphorePermit, Semaphore};
use tokio_tungstenite::accept_hdr_async_with_config;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;

use crate::audio_bridge::AudioSinkManager;
use crate::camera_bridge::CameraBridgeManager;
use crate::clipboard_watcher::{self, ClipboardHistoryStore, ClipboardHistorySummary};
use crate::desk_companion::DeskCompanionManager;
use crate::desktop_notify;
use crate::guest_remote::GuestInputEvent;
use crate::input_engine::{self, ClipboardPasteContext, InputCommand};
use crate::media_server::MediaRegistry;
use crate::mic_bridge::MicBridgeManager;
use crate::mpris_bridge::{self, MediaStateInfo};
use crate::pairing::{
    generate_challenge_nonce, verify_ed25519_signature, FileConsentMode, PairingManager,
    SessionTokenStore,
};
use crate::protocol::{
    baseline_v10_caps, default_pc_caps, hello_caps_hash, intersect_caps, now_millis,
    EcosystemEvent, ProtocolVersion, WireEnvelope, E_BAD_REQUEST, E_BUSY, E_FORBIDDEN,
    E_PROTOCOL_VERSION, E_UNSUPPORTED_TYPE, SUPPORTED_PROTOCOL_RANGE,
};
use crate::screen_bridge::ScreenStreamManager;
use crate::secure_channel::{EphemeralKeypair, SecureChannel};
use crate::transfer::TransferManager;
use crate::trust_circle::{TrustCircleManager, TrustCircleSyncPayload};
use crate::tv_adb_bridge::{self, DeviceCommand, DeviceTarget, TvMediaStateInfo};
use crate::tv_voice::TvVoiceManager;
use crate::universal_control::UniversalControlManager;

const MAX_RECENT_NOTIFICATIONS: usize = 25;
const MAX_SEEN_NOTIFICATIONS: usize = 200;
const MAX_RECENT_HANDOFFS: usize = 10;

/// Records `key` in a bounded FIFO/LRU-style seen cache.
/// Returns `true` if `key` is new, `false` if already seen (duplicate).
pub(crate) fn record_seen_notification(cache: &Mutex<VecDeque<String>>, key: &str) -> bool {
    let Ok(mut guard) = cache.lock() else {
        return true;
    };
    if guard.iter().any(|existing| existing == key) {
        return false;
    }
    if guard.len() >= MAX_SEEN_NOTIFICATIONS {
        guard.pop_front();
    }
    guard.push_back(key.to_string());
    true
}
/// Maximum WebSocket control/bulk message size (1 MiB, explicitly capped below tungstenite's 64 MiB default).
pub const MAX_WS_MESSAGE_BYTES: usize = 1024 * 1024;
/// Maximum concurrent unauthenticated sockets allowed at once.
pub const MAX_UNAUTHENTICATED_CONNS: usize = 16;
/// Pre-auth handshake deadline (seconds).
pub const PRE_AUTH_DEADLINE_SECS: u64 = 5;

#[derive(Debug, Clone, Serialize)]
pub struct MirroredNotification {
    pub notification_id: String,
    pub device_id: String,
    pub package_name: String,
    pub app_name: String,
    pub title: String,
    pub body: String,
    pub category: String,
    pub timestamp: u64,
    pub can_reply: bool,
    pub reply_label: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HandoffItem {
    pub device_id: String,
    pub activity_type: String,
    pub url: Option<String>,
    pub title: Option<String>,
    pub text: Option<String>,
    pub position_ms: Option<u64>,
    pub timestamp: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeviceTelemetryInfo {
    pub device_id: String,
    pub device_type: String,
    pub battery_pct: u8,
    pub charging: bool,
    pub wifi_rssi: Option<i32>,
    pub wifi_ssid: Option<String>,
    pub storage_free_mb: Option<u64>,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PhoneStorageSnapshot {
    pub request_id: String,
    pub folder: String,
    pub entries: Vec<serde_json::Value>,
    pub error: Option<String>,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ThemeSyncState {
    pub seed: u32,
    pub mode: String,
    pub use_dynamic_color: Option<bool>,
    pub preset_id: Option<String>,
    pub updated_at: u64,
    pub source_device_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionCapability {
    Screen,
    Camera,
    Mic,
    Audio,
    Storage,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq, Eq)]
pub struct SessionGrantsSnapshot {
    pub screen_device_id: Option<String>,
    pub camera_device_id: Option<String>,
    pub mic_device_id: Option<String>,
    pub audio_device_id: Option<String>,
    pub storage_device_id: Option<String>,
}

/// Binds PC-initiated temporary stream/storage grants to the specific `device_id` selected
/// by the PC user, preventing other paired devices from attaching while a session is active.
#[derive(Default)]
pub struct SessionGrantStore {
    grants: Mutex<HashMap<SessionCapability, String>>,
}

impl SessionGrantStore {
    pub fn grant(&self, cap: SessionCapability, device_id: &str) {
        if let Ok(mut map) = self.grants.lock() {
            map.insert(cap, device_id.to_string());
        }
    }

    pub fn revoke(&self, cap: SessionCapability) {
        if let Ok(mut map) = self.grants.lock() {
            map.remove(&cap);
        }
    }

    pub fn revoke_if_owner(&self, cap: SessionCapability, device_id: &str) {
        if let Ok(mut map) = self.grants.lock() {
            if map.get(&cap).map(|id| id == device_id).unwrap_or(false) {
                map.remove(&cap);
            }
        }
    }

    pub fn revoke_for_device(&self, device_id: &str) {
        if let Ok(mut map) = self.grants.lock() {
            map.retain(|_, owner| owner != device_id);
        }
    }

    pub fn is_granted_to(&self, cap: SessionCapability, device_id: &str) -> bool {
        self.grants
            .lock()
            .ok()
            .and_then(|map| map.get(&cap).map(|owner| owner == device_id))
            .unwrap_or(false)
    }

    pub fn granted_device(&self, cap: SessionCapability) -> Option<String> {
        self.grants
            .lock()
            .ok()
            .and_then(|map| map.get(&cap).cloned())
    }

    pub fn snapshot(&self) -> SessionGrantsSnapshot {
        self.grants
            .lock()
            .map(|map| SessionGrantsSnapshot {
                screen_device_id: map.get(&SessionCapability::Screen).cloned(),
                camera_device_id: map.get(&SessionCapability::Camera).cloned(),
                mic_device_id: map.get(&SessionCapability::Mic).cloned(),
                audio_device_id: map.get(&SessionCapability::Audio).cloned(),
                storage_device_id: map.get(&SessionCapability::Storage).cloned(),
            })
            .unwrap_or_default()
    }
}

pub struct ServiceState {
    pub device_id: String,
    pub device_name: String,
    pub ws_port: u16,
    pub display_backend: String,
    input_ready: Arc<AtomicBool>,
    pub input_tx: mpsc::UnboundedSender<InputCommand>,
    pub adb_tx: mpsc::UnboundedSender<DeviceCommand>,
    pub clipboard: Arc<Mutex<Option<Clipboard>>>,
    pub last_remote_clipboard: Arc<Mutex<Option<String>>>,
    pub clipboard_history: Arc<ClipboardHistoryStore>,
    pub pairing: Arc<PairingManager>,
    pub trust_circle: Arc<TrustCircleManager>,
    pub sessions: Arc<SessionTokenStore>,
    pub transfers: Arc<TransferManager>,
    pub media_registry: MediaRegistry,
    pub pre_auth_semaphore: Arc<Semaphore>,
    pub pre_auth_timeout: Duration,
    pub outbound_tx: broadcast::Sender<String>,
    pub notifications: Mutex<VecDeque<MirroredNotification>>,
    seen_notifications: Mutex<VecDeque<String>>,
    pub handoffs: Mutex<VecDeque<HandoffItem>>,
    pub peer_telemetry: Mutex<HashMap<String, DeviceTelemetryInfo>>,
    pub low_battery_notified: Mutex<HashSet<String>>,
    pub last_capture_path: Mutex<Option<String>>,
    pub storage_snapshot: Mutex<Option<PhoneStorageSnapshot>>,
    pub files_mount: Arc<crate::files_mount::FilesMountManager>,
    pub current_media: Arc<Mutex<Option<MediaStateInfo>>>,
    pub tv_media: Arc<Mutex<Option<TvMediaStateInfo>>>,
    pub phone_media: Arc<Mutex<Option<TvMediaStateInfo>>>,
    pub tv_media_refresh: Arc<Notify>,
    pub tv_voice: Arc<TvVoiceManager>,
    pub audio: Arc<AudioSinkManager>,
    pub mic: Arc<MicBridgeManager>,
    pub camera: Arc<CameraBridgeManager>,
    pub screen: Arc<ScreenStreamManager>,
    pub universal_control: Arc<UniversalControlManager>,
    pub session_grants: Arc<SessionGrantStore>,
    pub connected_peers: Mutex<HashMap<String, usize>>,
    pub peer_last_heartbeat: Mutex<HashMap<String, std::time::Instant>>,
    pub peer_last_seen_ms: Mutex<HashMap<String, u64>>,
    pub theme_state: Mutex<Option<ThemeSyncState>>,
    pub desk_companion: Arc<DeskCompanionManager>,
    pub paste_ctx: ClipboardPasteContext,
    pub native_notify: bool,
}

pub fn detect_display_backend() -> String {
    #[cfg(target_os = "linux")]
    {
        if let Ok(session) = std::env::var("XDG_SESSION_TYPE") {
            let normalized = session.trim().to_lowercase();
            if !normalized.is_empty() {
                return normalized;
            }
        }
        if std::env::var("WAYLAND_DISPLAY").is_ok() {
            return "wayland".to_string();
        }
        if std::env::var("DISPLAY").is_ok() {
            return "x11".to_string();
        }
        return "headless".to_string();
    }
    #[cfg(target_os = "windows")]
    {
        return "win32".to_string();
    }
    #[cfg(target_os = "macos")]
    {
        return "macos".to_string();
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        return "unknown".to_string();
    }
}

impl ServiceState {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        device_id: String,
        device_name: String,
        ws_port: u16,
        pairing: Arc<PairingManager>,
        trust_circle: Arc<TrustCircleManager>,
        sessions: Arc<SessionTokenStore>,
        transfers: Arc<TransferManager>,
        media_registry: MediaRegistry,
        outbound_tx: broadcast::Sender<String>,
    ) -> Self {
        let display_backend = detect_display_backend();
        let input_ready = Arc::new(AtomicBool::new(false));
        let adb_tx = tv_adb_bridge::spawn_tv_adb_bridge();

        let clipboard = match Clipboard::new() {
            Ok(cb) => Some(cb),
            Err(err) => {
                eprintln!(
                    "[Ecosystem] Warning: OS clipboard handle unavailable ({:?})",
                    err
                );
                None
            }
        };
        let clipboard_arc = Arc::new(Mutex::new(clipboard));
        let last_remote_clipboard = Arc::new(Mutex::new(None));
        let paste_ctx = ClipboardPasteContext::new(
            Arc::clone(&clipboard_arc),
            Arc::clone(&last_remote_clipboard),
        );
        let input_tx = input_engine::spawn_input_engine(
            display_backend.clone(),
            Arc::clone(&input_ready),
            paste_ctx.clone(),
        );

        Self {
            device_id,
            device_name,
            ws_port,
            display_backend,
            input_ready,
            input_tx,
            adb_tx,
            clipboard: clipboard_arc,
            last_remote_clipboard,
            clipboard_history: Arc::new(ClipboardHistoryStore::new()),
            pairing,
            trust_circle,
            sessions,
            transfers,
            media_registry,
            pre_auth_semaphore: Arc::new(Semaphore::new(MAX_UNAUTHENTICATED_CONNS)),
            pre_auth_timeout: Duration::from_secs(PRE_AUTH_DEADLINE_SECS),
            outbound_tx,
            notifications: Mutex::new(VecDeque::with_capacity(MAX_RECENT_NOTIFICATIONS)),
            seen_notifications: Mutex::new(VecDeque::with_capacity(MAX_SEEN_NOTIFICATIONS)),
            handoffs: Mutex::new(VecDeque::with_capacity(MAX_RECENT_HANDOFFS)),
            peer_telemetry: Mutex::new(HashMap::new()),
            low_battery_notified: Mutex::new(HashSet::new()),
            last_capture_path: Mutex::new(None),
            storage_snapshot: Mutex::new(None),
            files_mount: Arc::new(crate::files_mount::FilesMountManager::new()),
            current_media: Arc::new(Mutex::new(None)),
            tv_media: Arc::new(Mutex::new(None)),
            phone_media: Arc::new(Mutex::new(None)),
            tv_media_refresh: Arc::new(Notify::new()),
            tv_voice: Arc::new(TvVoiceManager::new_with_notify(true)),
            audio: Arc::new(AudioSinkManager::new()),
            mic: Arc::new(MicBridgeManager::new()),
            camera: Arc::new(CameraBridgeManager::new()),
            screen: Arc::new(ScreenStreamManager::new()),
            universal_control: Arc::new(UniversalControlManager::new()),
            session_grants: Arc::new(SessionGrantStore::default()),
            connected_peers: Mutex::new(HashMap::new()),
            peer_last_heartbeat: Mutex::new(HashMap::new()),
            peer_last_seen_ms: Mutex::new(HashMap::new()),
            theme_state: Mutex::new(None),
            desk_companion: Arc::new(DeskCompanionManager::default()),
            paste_ctx,
            native_notify: true,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_headless(
        device_id: String,
        device_name: String,
        ws_port: u16,
        pairing: Arc<PairingManager>,
        sessions: Arc<SessionTokenStore>,
        transfers: Arc<TransferManager>,
        media_registry: MediaRegistry,
        outbound_tx: broadcast::Sender<String>,
    ) -> Self {
        let (input_tx, mut input_rx) = mpsc::unbounded_channel();
        let (adb_tx, mut adb_rx) = mpsc::unbounded_channel();
        tokio::spawn(async move { while input_rx.recv().await.is_some() {} });
        tokio::spawn(async move { while adb_rx.recv().await.is_some() {} });
        let trust_circle = Arc::new(TrustCircleManager::new_in_dir(
            pairing.config_dir_path(),
            &device_id,
            &device_name,
            &pairing.public_key_b64(),
        ));
        let clipboard = Arc::new(Mutex::new(None));
        let last_remote_clipboard = Arc::new(Mutex::new(None));
        let paste_ctx = ClipboardPasteContext::new(
            Arc::clone(&clipboard),
            Arc::clone(&last_remote_clipboard),
        );
        Self {
            device_id,
            device_name,
            ws_port,
            display_backend: "headless".to_string(),
            input_ready: Arc::new(AtomicBool::new(false)),
            input_tx,
            adb_tx,
            clipboard,
            last_remote_clipboard,
            clipboard_history: Arc::new(ClipboardHistoryStore::new()),
            pairing,
            trust_circle,
            sessions,
            transfers,
            media_registry,
            pre_auth_semaphore: Arc::new(Semaphore::new(MAX_UNAUTHENTICATED_CONNS)),
            pre_auth_timeout: Duration::from_secs(PRE_AUTH_DEADLINE_SECS),
            outbound_tx,
            notifications: Mutex::new(VecDeque::with_capacity(MAX_RECENT_NOTIFICATIONS)),
            seen_notifications: Mutex::new(VecDeque::with_capacity(MAX_SEEN_NOTIFICATIONS)),
            handoffs: Mutex::new(VecDeque::with_capacity(MAX_RECENT_HANDOFFS)),
            peer_telemetry: Mutex::new(HashMap::new()),
            low_battery_notified: Mutex::new(HashSet::new()),
            last_capture_path: Mutex::new(None),
            storage_snapshot: Mutex::new(None),
            files_mount: Arc::new(crate::files_mount::FilesMountManager::new()),
            current_media: Arc::new(Mutex::new(None)),
            tv_media: Arc::new(Mutex::new(None)),
            phone_media: Arc::new(Mutex::new(None)),
            tv_media_refresh: Arc::new(Notify::new()),
            tv_voice: Arc::new(TvVoiceManager::new_with_notify(false)),
            audio: Arc::new(AudioSinkManager::new()),
            mic: Arc::new(MicBridgeManager::new()),
            camera: Arc::new(CameraBridgeManager::new()),
            screen: Arc::new(ScreenStreamManager::new()),
            universal_control: Arc::new(UniversalControlManager::new()),
            session_grants: Arc::new(SessionGrantStore::default()),
            connected_peers: Mutex::new(HashMap::new()),
            peer_last_heartbeat: Mutex::new(HashMap::new()),
            peer_last_seen_ms: Mutex::new(HashMap::new()),
            theme_state: Mutex::new(None),
            desk_companion: Arc::new(DeskCompanionManager::default()),
            paste_ctx,
            native_notify: false,
        }
    }

    #[cfg(test)]
    fn new_dry_run(
        pairing: Arc<PairingManager>,
        sessions: Arc<SessionTokenStore>,
        download_dir: std::path::PathBuf,
    ) -> (
        Self,
        mpsc::UnboundedReceiver<InputCommand>,
        mpsc::UnboundedReceiver<DeviceCommand>,
    ) {
        let (input_tx, input_rx) = mpsc::unbounded_channel();
        let (adb_tx, adb_rx) = mpsc::unbounded_channel();
        let (outbound_tx, _) = broadcast::channel(32);
        let device_id = pairing.device_id();
        let trust_circle = Arc::new(TrustCircleManager::new_in_dir(
            pairing.config_dir_path(),
            &device_id,
            "Test-PC",
            &pairing.public_key_b64(),
        ));
        let clipboard = Arc::new(Mutex::new(None));
        let last_remote_clipboard = Arc::new(Mutex::new(None));
        let paste_ctx = ClipboardPasteContext::new(
            Arc::clone(&clipboard),
            Arc::clone(&last_remote_clipboard),
        );
        let state = Self {
            device_id,
            device_name: "Test-PC".to_string(),
            ws_port: 0,
            display_backend: "headless".to_string(),
            input_ready: Arc::new(AtomicBool::new(false)),
            input_tx,
            adb_tx,
            clipboard,
            last_remote_clipboard,
            clipboard_history: Arc::new(ClipboardHistoryStore::new()),
            pairing,
            trust_circle,
            sessions,
            transfers: Arc::new(TransferManager::new(
                download_dir,
                crate::transfer::DEFAULT_MAX_TRANSFER_BYTES,
            )),
            media_registry: MediaRegistry::default(),
            pre_auth_semaphore: Arc::new(Semaphore::new(MAX_UNAUTHENTICATED_CONNS)),
            pre_auth_timeout: Duration::from_secs(PRE_AUTH_DEADLINE_SECS),
            outbound_tx,
            notifications: Mutex::new(VecDeque::with_capacity(MAX_RECENT_NOTIFICATIONS)),
            seen_notifications: Mutex::new(VecDeque::with_capacity(MAX_SEEN_NOTIFICATIONS)),
            handoffs: Mutex::new(VecDeque::with_capacity(MAX_RECENT_HANDOFFS)),
            peer_telemetry: Mutex::new(HashMap::new()),
            low_battery_notified: Mutex::new(HashSet::new()),
            last_capture_path: Mutex::new(None),
            storage_snapshot: Mutex::new(None),
            files_mount: Arc::new(crate::files_mount::FilesMountManager::new()),
            current_media: Arc::new(Mutex::new(None)),
            tv_media: Arc::new(Mutex::new(None)),
            phone_media: Arc::new(Mutex::new(None)),
            tv_media_refresh: Arc::new(Notify::new()),
            tv_voice: Arc::new(TvVoiceManager::new_with_notify(false)),
            audio: Arc::new(AudioSinkManager::new()),
            mic: Arc::new(MicBridgeManager::new()),
            camera: Arc::new(CameraBridgeManager::new()),
            screen: Arc::new(ScreenStreamManager::new()),
            universal_control: Arc::new(UniversalControlManager::new()),
            session_grants: Arc::new(SessionGrantStore::default()),
            connected_peers: Mutex::new(HashMap::new()),
            peer_last_heartbeat: Mutex::new(HashMap::new()),
            peer_last_seen_ms: Mutex::new(HashMap::new()),
            theme_state: Mutex::new(None),
            desk_companion: Arc::new(DeskCompanionManager::default()),
            paste_ctx,
            native_notify: false,
        };
        (state, input_rx, adb_rx)
    }

    pub fn record_peer_heartbeat(&self, device_id: &str) {
        if let Ok(mut map) = self.peer_last_heartbeat.lock() {
            map.insert(device_id.to_string(), std::time::Instant::now());
        }
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        if let Ok(mut map) = self.peer_last_seen_ms.lock() {
            map.insert(device_id.to_string(), now_ms);
        }
    }

    /// Returns `(lan_alive, latest_seen_ms, phone_name)` across paired phone peers.
    pub fn phone_lan_heartbeat_snapshot(
        &self,
        freshness_secs: u64,
    ) -> (bool, Option<u64>, Option<String>) {
        let phones: Vec<_> = self
            .pairing
            .list_peers()
            .into_iter()
            .filter(|p| p.device_type.eq_ignore_ascii_case("phone"))
            .collect();
        let connected = self
            .connected_peers
            .lock()
            .map(|m| m.keys().cloned().collect::<HashSet<String>>())
            .unwrap_or_default();
        let hb_map = self.peer_last_heartbeat.lock().ok();
        let seen_map = self.peer_last_seen_ms.lock().ok();
        let max_age = Duration::from_secs(freshness_secs);

        let mut lan_alive = false;
        let mut latest_seen_ms: Option<u64> = None;
        let mut phone_name: Option<String> = None;
        let mut alive_name: Option<String> = None;

        for p in phones {
            if phone_name.is_none() {
                phone_name = Some(p.device_name.clone());
            }
            if let Some(seen) = seen_map.as_ref().and_then(|m| m.get(&p.device_id).copied()) {
                if latest_seen_ms.map(|prev| seen > prev).unwrap_or(true) {
                    latest_seen_ms = Some(seen);
                    if alive_name.is_none() {
                        phone_name = Some(p.device_name.clone());
                    }
                }
            }
            let is_connected = connected.contains(&p.device_id);
            let is_fresh = hb_map
                .as_ref()
                .and_then(|m| m.get(&p.device_id))
                .map(|t| t.elapsed() <= max_age)
                .unwrap_or(false);
            if is_connected && is_fresh {
                lan_alive = true;
                alive_name = Some(p.device_name);
            }
        }
        if let Some(name) = alive_name {
            phone_name = Some(name);
        }
        (lan_alive, latest_seen_ms, phone_name)
    }

    pub fn on_peer_connected(&self, device_id: &str) {
        if let Ok(mut map) = self.connected_peers.lock() {
            *map.entry(device_id.to_string()).or_insert(0) += 1;
        }
        self.record_peer_heartbeat(device_id);
    }

    pub fn on_peer_disconnected(&self, device_id: &str) -> bool {
        let _ = self.input_tx.send(InputCommand::ReleaseAll);
        let (removed_last_for_peer, any_remaining) = if let Ok(mut map) = self.connected_peers.lock()
        {
            let removed = if let Some(count) = map.get_mut(device_id) {
                if *count > 1 {
                    *count -= 1;
                    false
                } else {
                    map.remove(device_id);
                    true
                }
            } else {
                false
            };
            (removed, !map.is_empty())
        } else {
            (false, false)
        };
        if !any_remaining {
            let _ = self.desk_companion.stop_recording_graceful();
        }
        removed_last_for_peer
    }

    pub fn connected_peer_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .connected_peers
            .lock()
            .map(|map| map.keys().cloned().collect())
            .unwrap_or_default();
        ids.sort();
        ids
    }

    pub fn resolve_session_target(
        &self,
        explicit_device_id: Option<&str>,
        preferred_type: Option<&str>,
    ) -> Result<String, String> {
        if let Some(raw) = explicit_device_id {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                if self.pairing.is_trusted(trimmed) {
                    return Ok(trimmed.to_string());
                }
                return Err("Selected device is not paired/trusted".to_string());
            }
        }

        let candidates: Vec<_> = self
            .pairing
            .list_peers()
            .into_iter()
            .filter(|p| {
                preferred_type
                    .map(|t| p.device_type.eq_ignore_ascii_case(t))
                    .unwrap_or(true)
            })
            .collect();

        let connected = self
            .connected_peers
            .lock()
            .map(|m| m.keys().cloned().collect::<HashSet<String>>())
            .unwrap_or_default();

        let connected_matches: Vec<_> = candidates
            .iter()
            .filter(|p| connected.contains(&p.device_id))
            .collect();
        if connected_matches.len() == 1 {
            return Ok(connected_matches[0].device_id.clone());
        }
        if connected_matches.len() > 1 {
            return Err(
                "Multiple paired devices are connected — select the specific target device in Ecosystem Hub first"
                    .to_string(),
            );
        }

        match candidates.len() {
            1 => Ok(candidates[0].device_id.clone()),
            0 => Err("No paired target device found — pair a device first".to_string()),
            _ => Err(
                "Multiple paired devices match — select the specific target device in Ecosystem Hub first"
                    .to_string(),
            ),
        }
    }

    pub fn is_input_ready(&self) -> bool {
        self.input_ready.load(Ordering::SeqCst)
    }

    pub fn list_notifications(&self) -> Vec<MirroredNotification> {
        self.notifications
            .lock()
            .map(|q| q.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn remove_notification(&self, notification_id: &str) {
        if let Ok(mut q) = self.notifications.lock() {
            q.retain(|item| item.notification_id != notification_id);
        }
    }

    pub fn clear_notifications(&self) {
        if let Ok(mut q) = self.notifications.lock() {
            q.clear();
        }
    }

    pub fn list_handoffs(&self) -> Vec<HandoffItem> {
        self.handoffs
            .lock()
            .map(|q| q.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn clear_handoffs(&self) {
        if let Ok(mut q) = self.handoffs.lock() {
            q.clear();
        }
    }

    pub fn current_media(&self) -> Option<MediaStateInfo> {
        self.current_media.lock().ok().and_then(|g| g.clone())
    }

    pub fn tv_media(&self) -> Option<TvMediaStateInfo> {
        self.tv_media.lock().ok().and_then(|g| g.clone())
    }

    pub fn phone_media(&self) -> Option<TvMediaStateInfo> {
        self.phone_media.lock().ok().and_then(|g| g.clone())
    }

    pub fn list_telemetry(&self) -> Vec<DeviceTelemetryInfo> {
        self.peer_telemetry
            .lock()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default()
    }

    pub fn list_clipboard_history(&self) -> Vec<ClipboardHistorySummary> {
        self.clipboard_history.list_summaries()
    }

    pub fn dispatch_guest_input(&self, ev: GuestInputEvent) {
        let cmd = match ev {
            GuestInputEvent::Move { dx, dy } => InputCommand::MouseMove { dx, dy },
            GuestInputEvent::Click { button, state } => InputCommand::MouseClick { button, state },
            GuestInputEvent::Scroll { dx, dy } => InputCommand::MouseScroll { dx, dy },
            GuestInputEvent::Key { key } => InputCommand::KeyAction { key },
        };
        let _ = self.input_tx.send(cmd);
    }

    pub fn last_capture_path(&self) -> Option<String> {
        self.last_capture_path.lock().ok().and_then(|g| g.clone())
    }

    pub fn phone_storage(&self) -> Option<PhoneStorageSnapshot> {
        self.storage_snapshot.lock().ok().and_then(|g| g.clone())
    }

    pub fn theme_state(&self) -> Option<ThemeSyncState> {
        self.theme_state.lock().ok().and_then(|g| g.clone())
    }

    pub fn set_theme_state(&self, next: ThemeSyncState) {
        if let Ok(mut guard) = self.theme_state.lock() {
            *guard = Some(next);
        }
    }
}

pub async fn start_ecosystem_listener(
    port: u16,
    state: Arc<ServiceState>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let addr = format!("0.0.0.0:{}", port);
    let listener = TcpListener::bind(&addr).await?;
    println!("[Ecosystem] Desktop WebSocket Server listening on: {}", addr);
    serve_ecosystem_listener(listener, state).await
}

pub async fn serve_ecosystem_listener(
    listener: TcpListener,
    state: Arc<ServiceState>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    while let Ok((stream, peer_addr)) = listener.accept().await {
        let _ = stream.set_nodelay(true);
        let Ok(pre_auth_permit) = Arc::clone(&state.pre_auth_semaphore).try_acquire_owned() else {
            eprintln!(
                "[Ecosystem][Security] Dropped pre-auth connection from {} (cap {} reached)",
                peer_addr, MAX_UNAUTHENTICATED_CONNS
            );
            drop(stream);
            continue;
        };
        let state_clone = Arc::clone(&state);
        tokio::spawn(async move {
            println!("[Ecosystem] New peer connected: {}", peer_addr);
            if let Err(err) = handle_connection(stream, peer_addr, state_clone, Some(pre_auth_permit)).await {
                eprintln!("[Ecosystem] Error with connection {}: {:?}", peer_addr, err);
            }
            println!("[Ecosystem] Peer disconnected: {}", peer_addr);
        });
    }

    Ok(())
}

struct ActiveBulkUpload {
    transfer_id: String,
    file: std::fs::File,
    declared_size: u64,
    bytes_written: u64,
    expected_chunk_index: u32,
}

struct ConnectionAuth {
    peer_ip: String,
    server_nonce: [u8; 32],
    server_caps: Vec<String>,
    server_hello_hash: [u8; 32],
    ephemeral: Option<EphemeralKeypair>,
    channel: Option<SecureChannel>,
    negotiated_proto: ProtocolVersion,
    negotiated_caps: Vec<String>,
    peer_app_version: Option<String>,
    authenticated_device_id: Option<String>,
    counted_connected: bool,
    skip_circle_syncs: usize,
    skip_theme_syncs: usize,
    skip_clipboard_syncs: usize,
    skip_text_inputs: usize,
    skip_mouse_inputs: usize,
    session_token: Option<String>,
    pre_auth_permit: Option<OwnedSemaphorePermit>,
    bulk_upload: Option<ActiveBulkUpload>,
    camera_in_gen: Option<u64>,
    mic_in_gen: Option<u64>,
}

impl ConnectionAuth {
    fn new(
        peer_ip: String,
        pre_auth_permit: Option<OwnedSemaphorePermit>,
    ) -> (Self, [u8; 32], String) {
        let server_nonce = generate_challenge_nonce();
        let ephemeral = EphemeralKeypair::generate();
        let eph_pub_bytes = ephemeral.public_bytes();
        let eph_pub_b64 = ephemeral.public_b64();
        let server_caps = default_pc_caps();
        let server_hello_hash = hello_caps_hash(ProtocolVersion::CURRENT, &server_caps);
        (
            Self {
                peer_ip,
                server_nonce,
                server_caps,
                server_hello_hash,
                ephemeral: Some(ephemeral),
                channel: None,
                negotiated_proto: ProtocolVersion::V1_0,
                negotiated_caps: baseline_v10_caps(),
                peer_app_version: None,
                authenticated_device_id: None,
                counted_connected: false,
                skip_circle_syncs: 0,
                skip_theme_syncs: 0,
                skip_clipboard_syncs: 0,
                skip_text_inputs: 0,
                skip_mouse_inputs: 0,
                session_token: None,
                pre_auth_permit,
                bulk_upload: None,
                camera_in_gen: None,
                mic_in_gen: None,
            },
            eph_pub_bytes,
            eph_pub_b64,
        )
    }

    fn has_cap(&self, cap: &str) -> bool {
        self.negotiated_caps.iter().any(|c| c == cap)
    }

    fn mark_authenticated(&mut self, state: &ServiceState, device_id: String, token: String) {
        if self.counted_connected {
            if let Some(prev) = self.authenticated_device_id.as_deref() {
                if prev != device_id {
                    state.on_peer_disconnected(prev);
                    self.counted_connected = false;
                }
            }
        }
        if !self.counted_connected {
            state.on_peer_connected(&device_id);
            self.counted_connected = true;
        }
        self.authenticated_device_id = Some(device_id);
        self.session_token = Some(token);
        // Release pre-auth slot immediately after successful authentication
        self.pre_auth_permit = None;
    }
}

fn wrap_encrypted_envelope(
    server_device_id: &str,
    channel: &mut SecureChannel,
    plaintext_json: &str,
) -> Result<String, String> {
    let (counter, ciphertext) = channel.encrypt_text(plaintext_json)?;
    let frame = WireEnvelope::new(
        server_device_id.to_string(),
        EcosystemEvent::EncryptedFrame {
            counter,
            ciphertext,
        },
    );
    serde_json::to_string(&frame).map_err(|e| format!("Serialize encrypted frame failed: {}", e))
}

fn ws_config() -> WebSocketConfig {
    let mut cfg = WebSocketConfig::default();
    cfg.max_message_size = Some(MAX_WS_MESSAGE_BYTES);
    cfg.max_frame_size = Some(MAX_WS_MESSAGE_BYTES);
    cfg
}

async fn handle_connection(
    stream: TcpStream,
    peer_addr: SocketAddr,
    state: Arc<ServiceState>,
    pre_auth_permit: Option<OwnedSemaphorePermit>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let ws_stream = accept_hdr_async_with_config(
        stream,
        |req: &Request, response: Response| {
            if req.headers().contains_key("origin") {
                let mut err = ErrorResponse::new(Some("Browser Origin not permitted".to_string()));
                *err.status_mut() = StatusCode::FORBIDDEN;
                return Err(err);
            }
            Ok(response)
        },
        Some(ws_config()),
    )
    .await?;

    let (mut ws_write, mut ws_read) = ws_stream.split();
    let mut outbound_rx = state.outbound_tx.subscribe();
    let (mut auth, eph_pub_bytes, eph_pub_b64) =
        ConnectionAuth::new(peer_addr.ip().to_string(), pre_auth_permit);

    let app_version = env!("CARGO_PKG_VERSION").to_string();

    // 1) Announce PC identity metadata
    let ip = local_ip_address::local_ip()
        .map(|addr| addr.to_string())
        .unwrap_or_else(|_| "127.0.0.1".to_string());
    let beacon = WireEnvelope::new(
        state.device_id.clone(),
        EcosystemEvent::DiscoveryBeacon {
            device_name: state.device_name.clone(),
            device_type: "pc".to_string(),
            ip,
            port: state.ws_port,
            fingerprint: state.pairing.fingerprint(),
            app_version: Some(app_version.clone()),
        },
    );
    if let Ok(beacon_json) = serde_json::to_string(&beacon) {
        let _ = ws_write.send(Message::Text(beacon_json)).await;
    }

    // 2) Mutual-auth challenge binding server_hello_hash (proto 1.1 + caps) into Ed25519 signature
    let server_sig = state.pairing.sign_server_handshake(
        &auth.server_nonce,
        &eph_pub_bytes,
        Some(&auth.server_hello_hash),
    );
    let challenge = WireEnvelope::new(
        state.device_id.clone(),
        EcosystemEvent::AuthChallenge {
            nonce: BASE64.encode(auth.server_nonce),
            ephemeral_pubkey: eph_pub_b64,
            server_pubkey: state.pairing.public_key_b64(),
            server_signature: server_sig,
            proto: Some(ProtocolVersion::CURRENT),
            caps: Some(auth.server_caps.clone()),
            device_cert: state.trust_circle.certificate_for(&state.device_id),
            app_version: Some(app_version),
        },
    );
    if let Ok(challenge_json) = serde_json::to_string(&challenge) {
        let _ = ws_write.send(Message::Text(challenge_json)).await;
    }

    let auth_deadline = tokio::time::Instant::now() + state.pre_auth_timeout;
    let mut ws_ping_interval = tokio::time::interval_at(
        tokio::time::Instant::now() + Duration::from_secs(5),
        Duration::from_secs(5),
    );
    ws_ping_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let loop_result: Result<(), Box<dyn std::error::Error + Send + Sync>> = async {
        loop {
            let unauthed = auth.authenticated_device_id.is_none();
            tokio::select! {
                _ = tokio::time::sleep_until(auth_deadline), if unauthed => {
                    eprintln!("[Ecosystem][Security] Pre-auth handshake timeout for {}", peer_addr);
                    let _ = ws_write.send(Message::Close(None)).await;
                    break;
                }
                _ = ws_ping_interval.tick(), if !unauthed => {
                    if ws_write.send(Message::Ping(b"eco-hb".to_vec())).await.is_err() {
                        break;
                    }
                }
                inbound = ws_read.next() => {
                    let Some(msg_result) = inbound else {
                        break;
                    };
                    let msg = msg_result?;
                    if let Some(authed_id) = auth.authenticated_device_id.as_deref() {
                        if matches!(
                            msg,
                            Message::Ping(_)
                                | Message::Pong(_)
                                | Message::Text(_)
                                | Message::Binary(_)
                        ) {
                            state.record_peer_heartbeat(authed_id);
                        }
                    }
                    match msg {
                        Message::Ping(payload) => {
                            let _ = ws_write.send(Message::Pong(payload)).await;
                        }
                        Message::Pong(_) => {}
                        Message::Close(_) => break,
                        Message::Binary(bin) => {
                            // Encrypted binary frame: [u32 counter (BE)][AEAD ciphertext]
                            let Some(ch) = auth.channel.as_mut() else {
                                break;
                            };
                            if bin.len() < 4 + 16 {
                                eprintln!("[Ecosystem][Security] Truncated binary AEAD frame");
                                break;
                            }
                            let frame_counter = u32::from_be_bytes([bin[0], bin[1], bin[2], bin[3]]);
                            let ct = &bin[4..];

                            if auth.camera_in_gen.is_some() {
                                match ch.open_bytes(frame_counter as u64, ct) {
                                    Ok(jpeg) => state.camera.push_jpeg_frame(&jpeg),
                                    Err(err) => {
                                        eprintln!("[Ecosystem][Camera] AEAD decrypt failed: {}", err);
                                        break;
                                    }
                                }
                                continue;
                            }

                            if auth.mic_in_gen.is_some() {
                                match ch.open_bytes(frame_counter as u64, ct) {
                                    Ok(pcm) => state.mic.push_pcm_chunk(&pcm),
                                    Err(err) => {
                                        eprintln!("[Ecosystem][Mic] AEAD decrypt failed: {}", err);
                                        break;
                                    }
                                }
                                continue;
                            }

                            let Some(upload) = auth.bulk_upload.as_mut() else {
                                eprintln!("[Ecosystem][Security] Unexpected binary frame outside bulk transfer/stream");
                                break;
                            };
                            if frame_counter != upload.expected_chunk_index {
                                eprintln!(
                                    "[Ecosystem][Security] Out-of-order/replayed bulk chunk (expected {}, got {})",
                                    upload.expected_chunk_index, frame_counter
                                );
                                break;
                            }
                            let plaintext = match ch.open_bytes(frame_counter as u64, ct) {
                                Ok(pt) => pt,
                                Err(err) => {
                                    eprintln!("[Ecosystem][Security] Bulk chunk AEAD verify failed: {}", err);
                                    break;
                                }
                            };
                            let new_total = upload.bytes_written.saturating_add(plaintext.len() as u64);
                            if new_total > upload.declared_size {
                                eprintln!("[Ecosystem][Security] Bulk upload exceeded declared size");
                                break;
                            }
                            if let Err(err) = upload.file.write_all(&plaintext) {
                                eprintln!("[Ecosystem][Transfer] Disk write error: {}", err);
                                break;
                            }
                            upload.bytes_written = new_total;
                            upload.expected_chunk_index = upload.expected_chunk_index.wrapping_add(1);
                            state.transfers.update_progress(&upload.transfer_id, new_total);
                        }
                        Message::Text(text) => {
                            let outer = match serde_json::from_str::<WireEnvelope>(&text) {
                                Ok(env) => env,
                                Err(_) => {
                                    let reply = WireEnvelope::error_reply(
                                        &state.device_id,
                                        E_BAD_REQUEST,
                                        "Malformed outer JSON envelope",
                                        None,
                                        false,
                                    );
                                    if let Ok(j) = serde_json::to_string(&reply) {
                                        let _ = ws_write.send(Message::Text(j)).await;
                                    }
                                    continue;
                                }
                            };

                            // Phase A: Before encrypted channel is established, ONLY `key_exchange` is accepted
                            if auth.channel.is_none() {
                                match outer.event {
                                    EcosystemEvent::KeyExchange {
                                        ephemeral_pubkey,
                                        client_nonce,
                                        proto,
                                        caps,
                                        app_version,
                                    } => {
                                        // M1: Major protocol version check
                                        let (negotiated_proto, negotiated_caps, srv_hh, cli_hh) =
                                            match proto {
                                                None => {
                                                    // Legacy v1.0 baseline (v0.4.0-style client)
                                                    (
                                                        ProtocolVersion::V1_0,
                                                        intersect_caps(&auth.server_caps, &baseline_v10_caps()),
                                                        None,
                                                        None,
                                                    )
                                                }
                                                Some(p) if !p.is_compatible_with(ProtocolVersion::CURRENT) => {
                                                    let err_env = WireEnvelope::error_reply(
                                                        &state.device_id,
                                                        E_PROTOCOL_VERSION,
                                                        format!(
                                                            "Unsupported protocol major version {}.{} (supported: {})",
                                                            p.major, p.minor, SUPPORTED_PROTOCOL_RANGE
                                                        ),
                                                        outer.id,
                                                        false,
                                                    );
                                                    if let Ok(j) = serde_json::to_string(&err_env) {
                                                        let _ = ws_write.send(Message::Text(j)).await;
                                                    }
                                                    let _ = ws_write.send(Message::Close(None)).await;
                                                    break;
                                                }
                                                Some(p) => {
                                                    let client_caps = caps.unwrap_or_else(baseline_v10_caps);
                                                    let ch_hash = hello_caps_hash(p, &client_caps);
                                                    let neg = intersect_caps(&auth.server_caps, &client_caps);
                                                    (p, neg, Some(auth.server_hello_hash), Some(ch_hash))
                                                }
                                            };

                                        let Some(eph) = auth.ephemeral.take() else {
                                            break;
                                        };
                                        let peer_pub_vec = match BASE64.decode(&ephemeral_pubkey) {
                                            Ok(v) if v.len() == 32 => v,
                                            _ => {
                                                eprintln!("[Ecosystem][Security] Invalid client ephemeral_pubkey");
                                                break;
                                            }
                                        };
                                        let cli_nonce_vec = match BASE64.decode(&client_nonce) {
                                            Ok(v) if v.len() == 32 => v,
                                            _ => {
                                                eprintln!("[Ecosystem][Security] Invalid client_nonce");
                                                break;
                                            }
                                        };
                                        let mut peer_pub = [0u8; 32];
                                        peer_pub.copy_from_slice(&peer_pub_vec);
                                        let mut cli_nonce = [0u8; 32];
                                        cli_nonce.copy_from_slice(&cli_nonce_vec);

                                        match eph.derive_channel(
                                            true,
                                            &state.device_id,
                                            &state.pairing.public_key_bytes(),
                                            &auth.server_nonce,
                                            &cli_nonce,
                                            &peer_pub,
                                            srv_hh.as_ref(),
                                            cli_hh.as_ref(),
                                        ) {
                                            Ok(ch) => {
                                                auth.negotiated_proto = negotiated_proto;
                                                auth.negotiated_caps = negotiated_caps;
                                                auth.peer_app_version = app_version;
                                                auth.channel = Some(ch);
                                            }
                                            Err(err) => {
                                                eprintln!("[Ecosystem][Security] Key exchange failed: {}", err);
                                                break;
                                            }
                                        }
                                    }
                                    _ => {
                                        eprintln!("[Ecosystem][Security] Blocked plaintext frame before key_exchange");
                                        if let Some(ack_seq) = outer.seq {
                                            let err_ack = WireEnvelope::new(
                                                state.device_id.clone(),
                                                EcosystemEvent::Ack {
                                                    ack_seq,
                                                    status: "error".to_string(),
                                                    error: Some("encryption_required".to_string()),
                                                },
                                            );
                                            if let Ok(j) = serde_json::to_string(&err_ack) {
                                                let _ = ws_write.send(Message::Text(j)).await;
                                            }
                                        } else {
                                            let err_env = WireEnvelope::error_reply(
                                                &state.device_id,
                                                E_FORBIDDEN,
                                                "encryption_required",
                                                outer.id,
                                                false,
                                            );
                                            if let Ok(j) = serde_json::to_string(&err_env) {
                                                let _ = ws_write.send(Message::Text(j)).await;
                                            }
                                        }
                                    }
                                }
                                continue;
                            }

                            // Phase B: Encrypted channel active — ONLY valid `encrypted_frame` accepted!
                            let (counter, ciphertext) = match outer.event {
                                EcosystemEvent::EncryptedFrame { counter, ciphertext } => {
                                    (counter, ciphertext)
                                }
                                _ => {
                                    eprintln!("[Ecosystem][Security] Rejected unencrypted frame on encrypted channel");
                                    break;
                                }
                            };

                            let decrypted_json = {
                                let ch = auth.channel.as_mut().unwrap();
                                match ch.decrypt_text(counter, &ciphertext) {
                                    Ok(pt) => pt,
                                    Err(err) => {
                                        eprintln!("[Ecosystem][Security] AEAD decrypt failed: {}", err);
                                        break;
                                    }
                                }
                            };

                            // Parse decrypted envelope; unknown message types after auth get E_UNSUPPORTED_TYPE
                            match serde_json::from_str::<WireEnvelope>(&decrypted_json) {
                                Ok(inner_env) => {
                                    // Special bulk-channel open handling
                                    if let EcosystemEvent::TransferOpen {
                                        ref transfer_id,
                                        ref direction,
                                        offset,
                                    } = inner_env.event
                                    {
                                        let Some(authed_id) = auth.authenticated_device_id.clone() else {
                                            let err = WireEnvelope::error_reply(
                                                &state.device_id,
                                                E_FORBIDDEN,
                                                "unauthenticated",
                                                inner_env.id.clone(),
                                                false,
                                            );
                                            if let Ok(j) = serde_json::to_string(&err) {
                                                let ch = auth.channel.as_mut().unwrap();
                                                if let Ok(w) = wrap_encrypted_envelope(&state.device_id, ch, &j) {
                                                    let _ = ws_write.send(Message::Text(w)).await;
                                                }
                                            }
                                            break;
                                        };
                                        if authed_id != inner_env.device_id || !auth.has_cap("files.v2") {
                                            break;
                                        }

                                        if direction == "upload" {
                                            match state.transfers.open_bulk_upload(&authed_id, transfer_id, offset) {
                                                Ok((file, declared_size, _chunk_size)) => {
                                                    // Derive fresh bulk stream counter starting at 0 for binary chunks?
                                                    // Wait: keep the same SecureChannel; align chunk_index with recv_counter OR
                                                    // use a dedicated transfer_open reply and track chunk_index explicitly.
                                                    // To keep AEAD nonce strictly monotonic without nonce reuse, we reset expected_chunk_index
                                                    // to the next AEAD counter (which is 2 after auth_response + transfer_open, OR use counter from channel).
                                                    // Let's check: open_bytes requires `counter == ch.recv_counter`!
                                                    // Wait: let's encode the exact AEAD counter in the 4-byte chunk header OR pass recv_counter!
                                                    // Better yet: let's document chunk_index = sequential 0,1,2... AND pass it to a dedicated
                                                    // `open_bulk_chunk(chunk_index)` or pass counter directly?
                                                    // Checking M2 spec: "binary frames [u32 chunk_index][ciphertext]. Add seal_bytes and open_bytes...
                                                    // Poly1305 authenticates every chunk and the counters give order and replay protection."
                                                    // Because the client already sent auth_response (counter 0) and transfer_open (counter 1),
                                                    // client's seal_bytes for chunk 0 produces counter=2 (u32), chunk 1 produces counter=3, etc.!
                                                    // So checking `chunk_index as u64 == ch.recv_counter` inside `ch.open_bytes(chunk_index as u64, ct)`
                                                    // gives BOTH exact counter alignment AND strict replay/reorder protection!
                                                    auth.bulk_upload = Some(ActiveBulkUpload {
                                                        transfer_id: transfer_id.clone(),
                                                        file,
                                                        declared_size,
                                                        bytes_written: offset,
                                                        expected_chunk_index: 0, // updated dynamically via open_bytes
                                                    });
                                                    // Reply with transfer_accept ack so client starts streaming binary frames
                                                    let ok_reply = WireEnvelope::new(
                                                        state.device_id.clone(),
                                                        EcosystemEvent::TransferAccept {
                                                            transfer_id: transfer_id.clone(),
                                                            offset,
                                                        },
                                                    )
                                                    .with_ref(inner_env.id.clone());
                                                    if let Ok(rj) = serde_json::to_string(&ok_reply) {
                                                        let ch = auth.channel.as_mut().unwrap();
                                                        if let Ok(w) = wrap_encrypted_envelope(&state.device_id, ch, &rj) {
                                                            ws_write.send(Message::Text(w)).await?;
                                                        }
                                                    }
                                                    // Synchronize expected_chunk_index to current recv_counter
                                                    // (Wait: let's allow chunk_index starting at 0 while open_bytes uses recv_counter,
                                                    // OR let client put the actual AEAD counter in the u32 header. Putting actual counter in u32
                                                    // makes `open_bytes(u32_hdr as u64, ct)` work cleanly with zero offset math!)
                                                    if let Some(ref mut up) = auth.bulk_upload {
                                                        // On a fresh bulk socket after auth_response(0) + transfer_open(1),
                                                        // the very next client AEAD counter is 2.
                                                        up.expected_chunk_index = (counter + 1) as u32;
                                                    }
                                                }
                                                Err(err) => {
                                                    eprintln!("[Ecosystem][Transfer] Rejected bulk upload open: {}", err);
                                                    let err_reply = WireEnvelope::error_reply(
                                                        &state.device_id,
                                                        E_FORBIDDEN,
                                                        err,
                                                        inner_env.id.clone(),
                                                        false,
                                                    );
                                                    if let Ok(j) = serde_json::to_string(&err_reply) {
                                                        let ch = auth.channel.as_mut().unwrap();
                                                        if let Ok(w) = wrap_encrypted_envelope(&state.device_id, ch, &j) {
                                                            let _ = ws_write.send(Message::Text(w)).await;
                                                        }
                                                    }
                                                    break;
                                                }
                                            }
                                            continue;
                                        } else if direction == "download" {
                                            match state.transfers.open_bulk_download(&authed_id, transfer_id, offset) {
                                                Ok((mut file, total_size, chunk_size)) => {
                                                    let ch = auth.channel.as_mut().unwrap();
                                                    let mut hasher = Sha256::new();
                                                    let mut buf = vec![0u8; chunk_size as usize];
                                                    let mut bytes_sent = offset;
                                                    let mut last_progress_emit = std::time::Instant::now();
                                                    let mut failed = false;
                                                    let mut cancelled = false;
                                                    loop {
                                                        if state.transfers.is_cancelled(transfer_id) {
                                                            cancelled = true;
                                                            break;
                                                        }
                                                        let n = match file.read(&mut buf) {
                                                            Ok(0) => break,
                                                            Ok(n) => n,
                                                            Err(_) => {
                                                                failed = true;
                                                                break;
                                                            }
                                                        };
                                                        hasher.update(&buf[..n]);
                                                        let (c, ct) = match ch.seal_bytes(&buf[..n]) {
                                                            Ok(v) => v,
                                                            Err(_) => {
                                                                failed = true;
                                                                break;
                                                            }
                                                        };
                                                        let mut frame = Vec::with_capacity(4 + ct.len());
                                                        frame.extend_from_slice(&(c as u32).to_be_bytes());
                                                        frame.extend_from_slice(&ct);
                                                        if ws_write.send(Message::Binary(frame)).await.is_err() {
                                                            failed = true;
                                                            break;
                                                        }
                                                        bytes_sent = bytes_sent.saturating_add(n as u64);
                                                        state.transfers.update_progress(transfer_id, bytes_sent);
                                                        if bytes_sent >= total_size
                                                            || last_progress_emit.elapsed() >= Duration::from_millis(120)
                                                        {
                                                            last_progress_emit = std::time::Instant::now();
                                                            let prog = WireEnvelope::new(
                                                                state.device_id.clone(),
                                                                EcosystemEvent::TransferProgress {
                                                                    transfer_id: transfer_id.clone(),
                                                                    bytes_transferred: bytes_sent,
                                                                    total_bytes: total_size,
                                                                },
                                                            );
                                                            if let Ok(pj) = serde_json::to_string(&prog) {
                                                                let _ = state.outbound_tx.send(pj);
                                                            }
                                                        }
                                                    }
                                                    if cancelled {
                                                        break;
                                                    }
                                                    if failed {
                                                        state.transfers.fail_transfer(transfer_id);
                                                        break;
                                                    }
                                                    let sha = hex::encode(hasher.finalize());
                                                    let done = WireEnvelope::new(
                                                        state.device_id.clone(),
                                                        EcosystemEvent::TransferDone {
                                                            transfer_id: transfer_id.clone(),
                                                            total_bytes: total_size,
                                                            sha256: sha,
                                                        },
                                                    );
                                                    let mut done_sent = false;
                                                    if let Ok(dj) = serde_json::to_string(&done) {
                                                        if let Ok(w) = wrap_encrypted_envelope(&state.device_id, ch, &dj) {
                                                            done_sent = ws_write.send(Message::Text(w)).await.is_ok();
                                                        }
                                                    }
                                                    if done_sent && bytes_sent >= total_size {
                                                        state.transfers.complete_download(transfer_id, bytes_sent);
                                                        let prog = WireEnvelope::new(
                                                            state.device_id.clone(),
                                                            EcosystemEvent::TransferProgress {
                                                                transfer_id: transfer_id.clone(),
                                                                bytes_transferred: total_size,
                                                                total_bytes: total_size,
                                                            },
                                                        );
                                                        if let Ok(pj) = serde_json::to_string(&prog) {
                                                            let _ = state.outbound_tx.send(pj);
                                                        }
                                                    } else {
                                                        state.transfers.fail_transfer(transfer_id);
                                                        break;
                                                    }
                                                }
                                                Err(err) => {
                                                    let err_reply = WireEnvelope::error_reply(
                                                        &state.device_id,
                                                        E_FORBIDDEN,
                                                        err,
                                                        inner_env.id.clone(),
                                                        false,
                                                    );
                                                    if let Ok(j) = serde_json::to_string(&err_reply) {
                                                        let ch = auth.channel.as_mut().unwrap();
                                                        if let Ok(w) = wrap_encrypted_envelope(&state.device_id, ch, &j) {
                                                            let _ = ws_write.send(Message::Text(w)).await;
                                                        }
                                                    }
                                                    break;
                                                }
                                            }
                                            continue;
                                        }
                                    }

                                    // Dedicated v0.7/v0.8 encrypted real-time binary streams (`audio_out`, `mic_in`, `camera_in`, `screen_out`, `cast_out`)
                                    if let EcosystemEvent::StreamOpen {
                                        ref stream_kind,
                                        sample_rate,
                                        channels,
                                        width,
                                        height,
                                        fps,
                                        rotation,
                                        mirror,
                                        ref token,
                                        ..
                                    } = inner_env.event
                                    {
                                        let Some(authed_id) = auth.authenticated_device_id.clone() else {
                                            break;
                                        };
                                        let Some(peer_perms) = state.pairing.peer_permissions(&authed_id) else {
                                            break;
                                        };
                                        if authed_id != inner_env.device_id {
                                            break;
                                        }

                                        // Permission Model v2: enforce permanent permission or per-device active PC session grant
                                        let stream_denied = match stream_kind.as_str() {
                                            "screen_out" => {
                                                if !peer_perms.screen
                                                    && !state.session_grants.is_granted_to(
                                                        SessionCapability::Screen,
                                                        &authed_id,
                                                    )
                                                {
                                                    Some("permission_denied:screen")
                                                } else {
                                                    None
                                                }
                                            }
                                            "camera_in" => {
                                                if !peer_perms.camera
                                                    && !state.session_grants.is_granted_to(
                                                        SessionCapability::Camera,
                                                        &authed_id,
                                                    )
                                                {
                                                    Some("permission_denied:camera")
                                                } else {
                                                    None
                                                }
                                            }
                                            "mic_in" => {
                                                if !peer_perms.mic
                                                    && !state.session_grants.is_granted_to(
                                                        SessionCapability::Mic,
                                                        &authed_id,
                                                    )
                                                {
                                                    Some("permission_denied:mic")
                                                } else {
                                                    None
                                                }
                                            }
                                            "audio_out" => {
                                                if !peer_perms.audio
                                                    && !state.session_grants.is_granted_to(
                                                        SessionCapability::Audio,
                                                        &authed_id,
                                                    )
                                                {
                                                    Some("permission_denied:audio")
                                                } else {
                                                    None
                                                }
                                            }
                                            _ => None,
                                        };
                                        if let Some(reason) = stream_denied {
                                            eprintln!(
                                                "[Ecosystem][Security] Blocked stream_open({}) -> {} for device_id={}",
                                                stream_kind, reason, authed_id
                                            );
                                            let err_env = WireEnvelope::error_reply(
                                                &state.device_id,
                                                E_FORBIDDEN,
                                                reason,
                                                inner_env.id.clone(),
                                                false,
                                            );
                                            if let Ok(ej) = serde_json::to_string(&err_env) {
                                                let ch = auth.channel.as_mut().unwrap();
                                                if let Ok(w) = wrap_encrypted_envelope(&state.device_id, ch, &ej) {
                                                    let _ = ws_write.send(Message::Text(w)).await;
                                                }
                                            }
                                            break;
                                        }

                                        if stream_kind == "camera_in" {
                                            let gen_id = state.camera.begin_incoming_stream(
                                                width.unwrap_or(1280),
                                                height.unwrap_or(720),
                                                fps.unwrap_or(30),
                                                rotation.unwrap_or(90),
                                                mirror.unwrap_or(false),
                                            );
                                            auth.camera_in_gen = Some(gen_id);
                                            let ack = WireEnvelope::new(
                                                state.device_id.clone(),
                                                EcosystemEvent::Ack {
                                                    ack_seq: inner_env.seq.unwrap_or(0),
                                                    status: "ok".to_string(),
                                                    error: None,
                                                },
                                            )
                                            .with_ref(inner_env.id.clone());
                                            if let Ok(aj) = serde_json::to_string(&ack) {
                                                let ch = auth.channel.as_mut().unwrap();
                                                if let Ok(w) = wrap_encrypted_envelope(&state.device_id, ch, &aj) {
                                                    ws_write.send(Message::Text(w)).await?;
                                                }
                                            }
                                            continue;
                                        }

                                        if stream_kind == "mic_in" {
                                            let gen_id = state.mic.begin_incoming_stream(
                                                sample_rate.unwrap_or(48_000),
                                                channels.unwrap_or(1),
                                            );
                                            auth.mic_in_gen = Some(gen_id);
                                            let ack = WireEnvelope::new(
                                                state.device_id.clone(),
                                                EcosystemEvent::Ack {
                                                    ack_seq: inner_env.seq.unwrap_or(0),
                                                    status: "ok".to_string(),
                                                    error: None,
                                                },
                                            )
                                            .with_ref(inner_env.id.clone());
                                            if let Ok(aj) = serde_json::to_string(&ack) {
                                                let ch = auth.channel.as_mut().unwrap();
                                                if let Ok(w) = wrap_encrypted_envelope(&state.device_id, ch, &aj) {
                                                    ws_write.send(Message::Text(w)).await?;
                                                }
                                            }
                                            continue;
                                        }

                                        if stream_kind == "cast_out" {
                                            let Some(tok) = token.as_deref() else {
                                                break;
                                            };
                                            let Some(path) = state.media_registry.resolve_cast_path(tok) else {
                                                break;
                                            };
                                            if let Ok(mut file) = std::fs::File::open(&path) {
                                                let ch = auth.channel.as_mut().unwrap();
                                                let mut buf = vec![0u8; 256 * 1024];
                                                loop {
                                                    let n = match file.read(&mut buf) {
                                                        Ok(0) => break,
                                                        Ok(n) => n,
                                                        Err(_) => break,
                                                    };
                                                    let (c, ct) = match ch.seal_bytes(&buf[..n]) {
                                                        Ok(v) => v,
                                                        Err(_) => break,
                                                    };
                                                    let mut frame = Vec::with_capacity(4 + ct.len());
                                                    frame.extend_from_slice(&(c as u32).to_be_bytes());
                                                    frame.extend_from_slice(&ct);
                                                    if ws_write.send(Message::Binary(frame)).await.is_err() {
                                                        break;
                                                    }
                                                }
                                            }
                                            break;
                                        }

                                        if stream_kind == "audio_out" {
                                            let mut rx = state.audio.subscribe();
                                            let ch = auth.channel.as_mut().unwrap();
                                            let ack = WireEnvelope::new(
                                                state.device_id.clone(),
                                                EcosystemEvent::Ack {
                                                    ack_seq: inner_env.seq.unwrap_or(0),
                                                    status: "ok".to_string(),
                                                    error: None,
                                                },
                                            )
                                            .with_ref(inner_env.id.clone());
                                            if let Ok(aj) = serde_json::to_string(&ack) {
                                                if let Ok(w) = wrap_encrypted_envelope(&state.device_id, ch, &aj) {
                                                    ws_write.send(Message::Text(w)).await?;
                                                }
                                            }
                                            loop {
                                                tokio::select! {
                                                    chunk = rx.recv() => {
                                                        match chunk {
                                                            Ok(pcm) => {
                                                                let (c, ct) = match ch.seal_bytes(&pcm) {
                                                                    Ok(v) => v,
                                                                    Err(_) => break,
                                                                };
                                                                let mut frame = Vec::with_capacity(4 + ct.len());
                                                                frame.extend_from_slice(&(c as u32).to_be_bytes());
                                                                frame.extend_from_slice(&ct);
                                                                if ws_write.send(Message::Binary(frame)).await.is_err() {
                                                                    break;
                                                                }
                                                            }
                                                            Err(broadcast::error::RecvError::Lagged(_)) => continue,
                                                            Err(_) => break,
                                                        }
                                                    }
                                                    inc = ws_read.next() => {
                                                        match inc {
                                                            Some(Ok(Message::Close(_))) | None => break,
                                                            Some(Ok(Message::Ping(p))) => {
                                                                let _ = ws_write.send(Message::Pong(p)).await;
                                                            }
                                                            _ => {}
                                                        }
                                                    }
                                                }
                                            }
                                            break;
                                        }

                                        if stream_kind == "screen_out" {
                                            if !state.screen.is_active() {
                                                state.screen.start(fps.unwrap_or(8), 72);
                                            }
                                            let mut rx = state.screen.subscribe();
                                            let ch = auth.channel.as_mut().unwrap();
                                            let ack = WireEnvelope::new(
                                                state.device_id.clone(),
                                                EcosystemEvent::Ack {
                                                    ack_seq: inner_env.seq.unwrap_or(0),
                                                    status: "ok".to_string(),
                                                    error: None,
                                                },
                                            )
                                            .with_ref(inner_env.id.clone());
                                            if let Ok(aj) = serde_json::to_string(&ack) {
                                                if let Ok(w) = wrap_encrypted_envelope(&state.device_id, ch, &aj) {
                                                    ws_write.send(Message::Text(w)).await?;
                                                }
                                            }
                                            loop {
                                                tokio::select! {
                                                    frame_res = rx.recv() => {
                                                        match frame_res {
                                                            Ok(jpeg) => {
                                                                let (c, ct) = match ch.seal_bytes(&jpeg) {
                                                                    Ok(v) => v,
                                                                    Err(_) => break,
                                                                };
                                                                let mut frame = Vec::with_capacity(4 + ct.len());
                                                                frame.extend_from_slice(&(c as u32).to_be_bytes());
                                                                frame.extend_from_slice(&ct);
                                                                if ws_write.send(Message::Binary(frame)).await.is_err() {
                                                                    break;
                                                                }
                                                            }
                                                            Err(broadcast::error::RecvError::Lagged(_)) => continue,
                                                            Err(_) => break,
                                                        }
                                                    }
                                                    inc = ws_read.next() => {
                                                        match inc {
                                                            Some(Ok(Message::Close(_))) | None => break,
                                                            Some(Ok(Message::Ping(p))) => {
                                                                let _ = ws_write.send(Message::Pong(p)).await;
                                                            }
                                                            _ => {}
                                                        }
                                                    }
                                                }
                                            }
                                            break;
                                        }
                                    }

                                    // Flush active bulk upload file before finalizing if `transfer_done` arrives on bulk socket
                                    if matches!(inner_env.event, EcosystemEvent::TransferDone { .. }) {
                                        if let Some(mut up) = auth.bulk_upload.take() {
                                            let _ = up.file.flush();
                                        }
                                    }

                                    if let Some(reply) = process_envelope_async(
                                        inner_env,
                                        &decrypted_json,
                                        &state,
                                        &mut auth,
                                    )
                                    .await
                                    {
                                        let push_media_snapshot = matches!(
                                            &reply.event,
                                            EcosystemEvent::AuthResult {
                                                authenticated: true,
                                                ..
                                            } | EcosystemEvent::PairResponse {
                                                accepted: true,
                                                ..
                                            }
                                        );
                                        if let Ok(reply_json) = serde_json::to_string(&reply) {
                                            let ch = auth.channel.as_mut().unwrap();
                                            if let Ok(wrapped) = wrap_encrypted_envelope(
                                                &state.device_id,
                                                ch,
                                                &reply_json,
                                            ) {
                                                ws_write.send(Message::Text(wrapped)).await?;
                                            }
                                        }
                                        if push_media_snapshot && auth.has_cap("media_control") {
                                            let ch = auth.channel.as_mut().unwrap();
                                            if let Some(pc_info) = state.current_media() {
                                                let env = WireEnvelope::new(
                                                    state.device_id.clone(),
                                                    EcosystemEvent::MediaState {
                                                        player: pc_info.player,
                                                        status: pc_info.status,
                                                        title: pc_info.title,
                                                        artist: pc_info.artist,
                                                        album: pc_info.album,
                                                        volume: pc_info.volume,
                                                        can_next: Some(pc_info.can_next),
                                                        can_prev: Some(pc_info.can_prev),
                                                        target: Some("pc".to_string()),
                                                        package_name: None,
                                                        position_ms: pc_info.position_ms,
                                                        duration_ms: pc_info.duration_ms,
                                                        can_seek: pc_info.can_seek,
                                                        url: pc_info.url,
                                                        muted: pc_info.muted,
                                                    },
                                                );
                                                if let Ok(mj) = serde_json::to_string(&env) {
                                                    if let Ok(w) = wrap_encrypted_envelope(&state.device_id, ch, &mj) {
                                                        ws_write.send(Message::Text(w)).await?;
                                                    }
                                                }
                                            }
                                            if let Some(tv_info) = state.tv_media() {
                                                let env = WireEnvelope::new(
                                                    state.device_id.clone(),
                                                    EcosystemEvent::MediaState {
                                                        player: tv_info.player,
                                                        status: tv_info.status,
                                                        title: tv_info.title,
                                                        artist: tv_info.artist,
                                                        album: tv_info.album,
                                                        volume: tv_info.volume,
                                                        can_next: Some(tv_info.can_next),
                                                        can_prev: Some(tv_info.can_prev),
                                                        target: Some("tv".to_string()),
                                                        package_name: tv_info.package_name,
                                                        position_ms: tv_info.position_ms,
                                                        duration_ms: tv_info.duration_ms,
                                                        can_seek: Some(tv_info.can_seek),
                                                        url: tv_info.url,
                                                        muted: Some(tv_info.muted),
                                                    },
                                                );
                                                if let Ok(tj) = serde_json::to_string(&env) {
                                                    if let Ok(w) = wrap_encrypted_envelope(&state.device_id, ch, &tj) {
                                                        ws_write.send(Message::Text(w)).await?;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                Err(_) => {
                                    // Unknown message type vs malformed JSON -> typed error reply (never silently dropped)
                                    let parsed_val = serde_json::from_str::<serde_json::Value>(&decrypted_json).ok();
                                    let ref_id = parsed_val
                                        .as_ref()
                                        .and_then(|v| v.get("id"))
                                        .and_then(|v| v.as_str())
                                        .map(|s| s.to_string());
                                    let msg_type = parsed_val
                                        .as_ref()
                                        .and_then(|v| v.get("type"))
                                        .and_then(|v| v.as_str());
                                    let (code, msg_text) = match msg_type {
                                        Some(t) if !t.is_empty() => (
                                            E_UNSUPPORTED_TYPE,
                                            format!("Unsupported or malformed message type '{}'", t),
                                        ),
                                        _ => (E_BAD_REQUEST, "Malformed decrypted JSON payload".to_string()),
                                    };
                                    let err_env = WireEnvelope::error_reply(
                                        &state.device_id,
                                        code,
                                        msg_text,
                                        ref_id,
                                        false,
                                    );
                                    if let Ok(j) = serde_json::to_string(&err_env) {
                                        let ch = auth.channel.as_mut().unwrap();
                                        if let Ok(w) = wrap_encrypted_envelope(&state.device_id, ch, &j) {
                                            ws_write.send(Message::Text(w)).await?;
                                        }
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                outbound = outbound_rx.recv(), if auth.bulk_upload.is_none() && auth.camera_in_gen.is_none() && auth.mic_in_gen.is_none() => {
                    if let Some(authed_id) = auth.authenticated_device_id.as_deref() {
                        if !state.pairing.is_trusted(authed_id)
                            || state.trust_circle.is_revoked(authed_id)
                        {
                            break;
                        }
                        if let Ok(serialized) = outbound {
                            let is_bulk_only = !auth.negotiated_caps.is_empty()
                                && auth.negotiated_caps.iter().all(|c| c == "files.v2");
                            let msg_type = serde_json::from_str::<serde_json::Value>(&serialized)
                                .ok()
                                .and_then(|v| {
                                    v.get("type")
                                        .and_then(|t| t.as_str())
                                        .map(|s| s.to_string())
                                });
                            let allow = if is_bulk_only {
                                false
                            } else {
                                match msg_type.as_deref() {
                                    Some("clipboard_sync") => {
                                        if auth.skip_clipboard_syncs > 0 {
                                            auth.skip_clipboard_syncs -= 1;
                                            false
                                        } else {
                                            state
                                                .pairing
                                                .peer_permissions(authed_id)
                                                .map(|p| p.clipboard)
                                                .unwrap_or(false)
                                        }
                                    }
                                    Some("trust_circle_sync") => {
                                        if auth.skip_circle_syncs > 0 {
                                            auth.skip_circle_syncs -= 1;
                                            false
                                        } else {
                                            auth.has_cap("trust_circle")
                                        }
                                    }
                                    Some("theme_sync") => {
                                        if auth.skip_theme_syncs > 0 {
                                            auth.skip_theme_syncs -= 1;
                                            false
                                        } else {
                                            auth.has_cap("theme_sync") || auth.has_cap("input")
                                        }
                                    }
                                    Some("media_state") => auth.has_cap("media_control"),
                                    Some("text_input") => {
                                        if auth.skip_text_inputs > 0 {
                                            auth.skip_text_inputs -= 1;
                                            false
                                        } else {
                                            auth.has_cap("input")
                                        }
                                    }
                                    Some("mouse_move")
                                    | Some("mouse_click")
                                    | Some("mouse_scroll") => {
                                        if auth.skip_mouse_inputs > 0 {
                                            auth.skip_mouse_inputs -= 1;
                                            false
                                        } else {
                                            auth.has_cap("input")
                                        }
                                    }
                                    _ => true,
                                }
                            };
                            if allow {
                                if let Some(ch) = auth.channel.as_mut() {
                                    if let Ok(wrapped) = wrap_encrypted_envelope(
                                        &state.device_id,
                                        ch,
                                        &serialized,
                                    ) {
                                        ws_write.send(Message::Text(wrapped)).await?;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }
    .await;

    if let Some(gen_id) = auth.camera_in_gen.take() {
        state.camera.end_incoming_stream_if_gen(gen_id);
    }
    if let Some(gen_id) = auth.mic_in_gen.take() {
        state.mic.end_incoming_stream_if_gen(gen_id);
    }
    if let Some(mut up) = auth.bulk_upload.take() {
        let _ = up.file.flush();
    }
    if let Some(token) = auth.session_token.take() {
        state.sessions.revoke(&token);
    }
    if let Some(authed_id) = auth.authenticated_device_id.as_deref() {
        if auth.counted_connected && state.on_peer_disconnected(authed_id) {
            if state
                .session_grants
                .is_granted_to(SessionCapability::Camera, authed_id)
            {
                state.camera.end_incoming_stream();
            }
            state.session_grants.revoke_for_device(authed_id);
            state.files_mount.on_peer_disconnected(authed_id);
        }
        // Hardened casting: revoke cast tokens tied to this peer when its control socket closes
        state.media_registry.revoke_for_device(authed_id);
    }

    loop_result
}

fn route_mouse_with_adb(
    state: &ServiceState,
    auth: &mut ConnectionAuth,
    target: Option<&str>,
    raw_json: &str,
    tv_adb_connected: bool,
    pc_cmd: InputCommand,
    tv_cmd: DeviceCommand,
) {
    if target == Some("tv") {
        if tv_adb_connected {
            let _ = state.adb_tx.send(tv_cmd);
        } else if state.outbound_tx.send(raw_json.to_string()).is_ok() {
            auth.skip_mouse_inputs += 1;
        }
    } else {
        let _ = state.input_tx.send(pc_cmd);
    }
}

async fn process_envelope_async(
    envelope: WireEnvelope,
    raw_json: &str,
    state: &Arc<ServiceState>,
    auth: &mut ConnectionAuth,
) -> Option<WireEnvelope> {
    let seq = envelope.seq;
    let msg_id = envelope.id.clone();
    let source_device_id = envelope.device_id.clone();
    let timestamp = envelope.timestamp;
    let (channel_binding, auth_code) = {
        let ch = auth.channel.as_ref()?;
        (*ch.channel_binding(), ch.auth_code())
    };

    match envelope.event {
        EcosystemEvent::AuthResponse {
            signature,
            device_cert,
        } => {
            let reply = if state.trust_circle.is_revoked(&source_device_id) {
                state.pairing.revoke_peer(&source_device_id);
                state.sessions.revoke_device(&source_device_id);
                state.media_registry.revoke_for_device(&source_device_id);
                state.session_grants.revoke_for_device(&source_device_id);
                eprintln!(
                    "[Ecosystem][Auth] Blocked revoked Trust Circle peer {}",
                    source_device_id
                );
                EcosystemEvent::AuthResult {
                    authenticated: false,
                    session_token: None,
                    negotiated_caps: None,
                    reason: Some("Device revoked by Trust Circle CRL".to_string()),
                }
            } else {
                let auth_outcome = match state.pairing.verify_trusted_peer_signature(
                    &source_device_id,
                    &channel_binding,
                    &signature,
                ) {
                    Ok(peer) => {
                        if let Some(ref cert) = device_cert {
                            let _ = state
                                .trust_circle
                                .verify_peer_certificate(cert, &source_device_id);
                        }
                        Ok((peer, false))
                    }
                    Err(pair_err) => {
                        if let Some(cert) = device_cert {
                            match state
                                .trust_circle
                                .verify_peer_certificate(&cert, &source_device_id)
                            {
                                Ok(()) => match verify_ed25519_signature(
                                    &cert.device_pubkey,
                                    &channel_binding,
                                    &signature,
                                ) {
                                    Ok(_) => Ok((
                                        state.pairing.admit_circle_peer(
                                            cert.device_id,
                                            cert.device_name,
                                            cert.device_type,
                                            cert.device_pubkey,
                                            timestamp,
                                            auth.peer_app_version.clone(),
                                        ),
                                        true,
                                    )),
                                    Err(sig_err) => Err(sig_err),
                                },
                                Err(cert_err) => Err(cert_err),
                            }
                        } else {
                            Err(pair_err)
                        }
                    }
                };

                match auth_outcome {
                    Ok((peer, via_circle)) => {
                        if let Some(prev) = auth.session_token.take() {
                            state.sessions.revoke(&prev);
                        }
                        let token = state.sessions.issue(&peer.device_id);
                        auth.mark_authenticated(state, peer.device_id.clone(), token.clone());
                        state
                            .pairing
                            .update_peer_app_version(&peer.device_id, auth.peer_app_version.clone());
                        if via_circle {
                            println!(
                                "[Ecosystem][Auth] Authenticated peer via Trust Circle certificate: {} ({}, proto {}.{}, caps {:?})",
                                peer.device_name,
                                peer.device_id,
                                auth.negotiated_proto.major,
                                auth.negotiated_proto.minor,
                                auth.negotiated_caps
                            );
                        } else {
                            println!(
                                "[Ecosystem][Auth] Mutually authenticated peer: {} ({}, proto {}.{}, caps {:?})",
                                peer.device_name,
                                peer.device_id,
                                auth.negotiated_proto.major,
                                auth.negotiated_proto.minor,
                                auth.negotiated_caps
                            );
                        }
                        EcosystemEvent::AuthResult {
                            authenticated: true,
                            session_token: Some(token),
                            negotiated_caps: Some(auth.negotiated_caps.clone()),
                            reason: None,
                        }
                    }
                    Err(reason) => {
                        eprintln!(
                            "[Ecosystem][Auth] Rejected auth_response from {}: {}",
                            source_device_id, reason
                        );
                        EcosystemEvent::AuthResult {
                            authenticated: false,
                            session_token: None,
                            negotiated_caps: None,
                            reason: Some(reason),
                        }
                    }
                }
            };
            return Some(WireEnvelope::new(state.device_id.clone(), reply).with_ref(msg_id));
        }

        EcosystemEvent::PairRequest {
            pin,
            device_name,
            device_type,
            public_key,
            signature,
        } => {
            let fingerprint = match state.pairing.validate_pair_credentials(
                &pin,
                &public_key,
                &signature,
                &channel_binding,
                &auth.peer_ip,
                &source_device_id,
            ) {
                Ok(fp) => fp,
                Err(reason) => {
                    return Some(
                        WireEnvelope::new(
                            state.device_id.clone(),
                            EcosystemEvent::PairResponse {
                                accepted: false,
                                public_key: None,
                                session_token: None,
                                negotiated_caps: None,
                                trust_circle_sync: None,
                                reason: Some(reason),
                            },
                        )
                        .with_ref(msg_id),
                    );
                }
            };

            let granted_perms = if state
                .pairing
                .consume_one_shot_tv_auto_approve(&pin, &device_type)
            {
                println!(
                    "[Ecosystem] Auto-approved ADB-initiated Smart TV pairing: {} ({})",
                    device_name, source_device_id
                );
                crate::pairing::PeerPermissions::default_for_device_type(&device_type)
            } else {
                let rx = state.pairing.request_user_approval(
                    source_device_id.clone(),
                    device_name.clone(),
                    device_type.clone(),
                    fingerprint.clone(),
                    auth_code,
                    timestamp,
                );

                let approval = tokio::time::timeout(Duration::from_secs(45), rx).await;
                match approval {
                    Ok(Ok(Some(perms))) => perms,
                    Ok(Ok(None)) => {
                        return Some(
                            WireEnvelope::new(
                                state.device_id.clone(),
                                EcosystemEvent::PairResponse {
                                    accepted: false,
                                    public_key: None,
                                    session_token: None,
                                    negotiated_caps: None,
                                    trust_circle_sync: None,
                                    reason: Some("Pairing denied by user on PC".to_string()),
                                },
                            )
                            .with_ref(msg_id),
                        );
                    }
                    _ => {
                        state.pairing.cancel_pending_pair(&source_device_id);
                        return Some(
                            WireEnvelope::new(
                                state.device_id.clone(),
                                EcosystemEvent::PairResponse {
                                    accepted: false,
                                    public_key: None,
                                    session_token: None,
                                    negotiated_caps: None,
                                    trust_circle_sync: None,
                                    reason: Some("Pairing confirmation timed out on PC".to_string()),
                                },
                            )
                            .with_ref(msg_id),
                        );
                    }
                }
            };

            let peer = state.pairing.commit_paired_peer(
                source_device_id,
                device_name,
                device_type,
                public_key,
                fingerprint,
                timestamp,
                granted_perms,
                auth.peer_app_version.clone(),
            );
            let _cert = state.trust_circle.issue_certificate(
                &peer.device_id,
                &peer.device_name,
                &peer.device_type,
                &peer.public_key,
            );
            let circle_sync = state.trust_circle.build_sync_payload();
            if let Ok(certs_val) = circle_sync
                .certificates
                .iter()
                .map(serde_json::to_value)
                .collect::<Result<Vec<_>, _>>()
            {
                let gossip = WireEnvelope::new(
                    state.device_id.clone(),
                    EcosystemEvent::TrustCircleSync {
                        circle_id: circle_sync.circle_id.clone(),
                        circle_pubkey: circle_sync.circle_pubkey.clone(),
                        certificates: certs_val,
                        crl_version: circle_sync.crl_version,
                        revoked_device_ids: circle_sync.revoked_device_ids.clone(),
                        crl_signature: circle_sync.crl_signature.clone(),
                    },
                );
                if let Ok(json) = serde_json::to_string(&gossip) {
                    if state.outbound_tx.send(json).is_ok() {
                        auth.skip_circle_syncs += 1;
                    }
                }
            }

            if let Some(prev) = auth.session_token.take() {
                state.sessions.revoke(&prev);
            }
            let token = state.sessions.issue(&peer.device_id);
            auth.mark_authenticated(state, peer.device_id.clone(), token.clone());
            println!(
                "[Ecosystem] Approved & paired peer: {} ({}, fp: {})",
                peer.device_name, peer.device_id, peer.fingerprint
            );
            return Some(
                WireEnvelope::new(
                    state.device_id.clone(),
                    EcosystemEvent::PairResponse {
                        accepted: true,
                        public_key: Some(state.pairing.public_key_b64()),
                        session_token: Some(token),
                        negotiated_caps: Some(auth.negotiated_caps.clone()),
                        trust_circle_sync: Some(circle_sync),
                        reason: None,
                    },
                )
                .with_ref(msg_id),
            );
        }

        EcosystemEvent::DiscoveryBeacon { .. }
        | EcosystemEvent::AuthChallenge { .. }
        | EcosystemEvent::KeyExchange { .. }
        | EcosystemEvent::EncryptedFrame { .. }
        | EcosystemEvent::AuthResult { .. }
        | EcosystemEvent::PairResponse { .. }
        | EcosystemEvent::Error { .. }
        | EcosystemEvent::Ack { .. } => return None,

        other_event => {
            // Strict authentication + live trust check
            let perms = match auth.authenticated_device_id.as_deref() {
                Some(authed_id) if authed_id == source_device_id => {
                    state.pairing.peer_permissions(authed_id)
                }
                _ => None,
            };

            let Some(perms) = perms else {
                eprintln!(
                    "[Ecosystem][Security] Blocked unauthenticated/revoked event from device_id={}",
                    source_device_id
                );
                if let Some(ack_seq) = seq {
                    return Some(
                        WireEnvelope::new(
                            state.device_id.clone(),
                            EcosystemEvent::Ack {
                                ack_seq,
                                status: "error".to_string(),
                                error: Some("unauthenticated".to_string()),
                            },
                        )
                        .with_ref(msg_id),
                    );
                }
                return Some(WireEnvelope::error_reply(
                    &state.device_id,
                    E_FORBIDDEN,
                    "unauthenticated",
                    msg_id,
                    false,
                ));
            };

            // Enforce per-device granular permissions (Permission Model v2)
            let required_perm_denied = match &other_event {
                EcosystemEvent::MouseMove { .. }
                | EcosystemEvent::MouseClick { .. }
                | EcosystemEvent::MouseScroll { .. }
                | EcosystemEvent::TextInput { .. }
                | EcosystemEvent::KeyAction { .. }
                | EcosystemEvent::LaunchApp { .. }
                | EcosystemEvent::RemotePointer { .. }
                | EcosystemEvent::DeskAppsRequest { .. }
                | EcosystemEvent::DeskAppLaunch { .. }
                | EcosystemEvent::DeskInputHeartbeat { .. } => {
                    if !perms.input {
                        Some("permission_denied:input")
                    } else {
                        None
                    }
                }
                EcosystemEvent::DeskSignature { .. } => {
                    if !perms.input {
                        Some("permission_denied:input")
                    } else if !perms.clipboard {
                        Some("permission_denied:clipboard")
                    } else {
                        None
                    }
                }
                EcosystemEvent::DeskCapture { .. } => {
                    if !perms.input && !perms.quick_actions {
                        Some("permission_denied:input")
                    } else {
                        None
                    }
                }
                EcosystemEvent::DeskPower { .. } => {
                    if !perms.quick_actions {
                        Some("permission_denied:quick_actions")
                    } else {
                        None
                    }
                }
                EcosystemEvent::TvVoiceSearch {
                    ref action,
                    ref mic_source,
                    ..
                } => {
                    if !perms.input {
                        Some("permission_denied:input")
                    } else if (action == "start_pc_mic"
                        || (action == "listen" && mic_source.as_deref() == Some("pc")))
                        && !perms.mic
                    {
                        Some("permission_denied:mic")
                    } else {
                        None
                    }
                }
                EcosystemEvent::MediaControl { ref target, .. }
                    if target.as_deref() == Some("tv") =>
                {
                    if !perms.input {
                        Some("permission_denied:input")
                    } else {
                        None
                    }
                }
                EcosystemEvent::ClipboardSync { .. } => {
                    if !perms.clipboard {
                        Some("permission_denied:clipboard")
                    } else {
                        None
                    }
                }
                EcosystemEvent::NotificationMirror { .. } => {
                    if !perms.notifications {
                        Some("permission_denied:notifications")
                    } else {
                        None
                    }
                }
                EcosystemEvent::DisplayStreamControl { ref action, .. } => {
                    if action == "start" {
                        if !perms.screen {
                            Some("permission_denied:screen")
                        } else {
                            None
                        }
                    } else if !perms.screen
                        && !state
                            .session_grants
                            .is_granted_to(SessionCapability::Screen, &source_device_id)
                    {
                        Some("permission_denied:screen")
                    } else {
                        None
                    }
                }
                EcosystemEvent::CameraCapture { .. } => {
                    if !perms.camera
                        && !state
                            .session_grants
                            .is_granted_to(SessionCapability::Camera, &source_device_id)
                    {
                        Some("permission_denied:camera")
                    } else {
                        None
                    }
                }
                EcosystemEvent::StorageListRequest { .. }
                | EcosystemEvent::StorageListResponse { .. } => {
                    if !perms.storage
                        && !state
                            .session_grants
                            .is_granted_to(SessionCapability::Storage, &source_device_id)
                    {
                        Some("permission_denied:storage")
                    } else {
                        None
                    }
                }
                EcosystemEvent::StorageMountControl { .. }
                | EcosystemEvent::StorageMountStatus { .. } => {
                    if !perms.storage
                        && !perms.files
                        && !state
                            .session_grants
                            .is_granted_to(SessionCapability::Storage, &source_device_id)
                    {
                        Some("permission_denied:storage")
                    } else {
                        None
                    }
                }
                EcosystemEvent::DeviceQuickAction { .. } => {
                    if !perms.quick_actions {
                        Some("permission_denied:quick_actions")
                    } else {
                        None
                    }
                }
                EcosystemEvent::FindDevice { ref target, .. } => {
                    if perms.quick_actions || (target == "pc" && perms.notifications) {
                        None
                    } else {
                        Some("permission_denied:quick_actions")
                    }
                }
                EcosystemEvent::TransferOffer { .. }
                | EcosystemEvent::TransferAccept { .. }
                | EcosystemEvent::TransferReject { .. }
                | EcosystemEvent::TransferOpen { .. }
                | EcosystemEvent::TransferProgress { .. }
                | EcosystemEvent::TransferCancel { .. }
                | EcosystemEvent::TransferDone { .. } => {
                    if !auth.has_cap("files.v2") {
                        Some("capability_not_negotiated:files.v2")
                    } else if perms.effective_files_mode() == FileConsentMode::Deny {
                        Some("permission_denied:files")
                    } else {
                        None
                    }
                }
                _ => None,
            };

            if let Some(err_reason) = required_perm_denied {
                eprintln!(
                    "[Ecosystem][Security] Blocked {} for device_id={}",
                    err_reason, source_device_id
                );
                if let Some(ack_seq) = seq {
                    return Some(
                        WireEnvelope::new(
                            state.device_id.clone(),
                            EcosystemEvent::Ack {
                                ack_seq,
                                status: "error".to_string(),
                                error: Some(err_reason.to_string()),
                            },
                        )
                        .with_ref(msg_id),
                    );
                }
                return Some(WireEnvelope::error_reply(
                    &state.device_id,
                    E_FORBIDDEN,
                    err_reason,
                    msg_id,
                    false,
                ));
            }

            match other_event {
                EcosystemEvent::MouseMove { dx, dy, target } => {
                    route_mouse_with_adb(
                        state,
                        auth,
                        target.as_deref(),
                        raw_json,
                        tv_adb_bridge::find_serial_for_target(DeviceTarget::Tv).is_some(),
                        InputCommand::MouseMove { dx, dy },
                        DeviceCommand::MouseMove {
                            target: DeviceTarget::Tv,
                            dx,
                            dy,
                        },
                    );
                }

                EcosystemEvent::MouseClick {
                    button,
                    state: btn_state,
                    target,
                } => {
                    route_mouse_with_adb(
                        state,
                        auth,
                        target.as_deref(),
                        raw_json,
                        tv_adb_bridge::find_serial_for_target(DeviceTarget::Tv).is_some(),
                        InputCommand::MouseClick {
                            button: button.clone(),
                            state: btn_state.clone(),
                        },
                        DeviceCommand::MouseClick {
                            target: DeviceTarget::Tv,
                            button,
                            state: btn_state,
                        },
                    );
                }

                EcosystemEvent::MouseScroll { dx, dy, target } => {
                    route_mouse_with_adb(
                        state,
                        auth,
                        target.as_deref(),
                        raw_json,
                        tv_adb_bridge::find_serial_for_target(DeviceTarget::Tv).is_some(),
                        InputCommand::MouseScroll { dx, dy },
                        DeviceCommand::MouseScroll {
                            target: DeviceTarget::Tv,
                            dx,
                            dy,
                        },
                    );
                }

                EcosystemEvent::TextInput { text, target } => {
                    if target.as_deref() == Some("tv") || target.as_deref() == Some("phone") {
                        let dev_target = if target.as_deref() == Some("phone") {
                            DeviceTarget::Phone
                        } else {
                            DeviceTarget::Tv
                        };
                        if text.is_ascii()
                            && tv_adb_bridge::find_serial_for_target(dev_target).is_some()
                        {
                            let _ = state.adb_tx.send(DeviceCommand::Text {
                                target: dev_target,
                                text,
                            });
                        } else if state.outbound_tx.send(raw_json.to_string()).is_ok() {
                            auth.skip_text_inputs += 1;
                        }
                    } else {
                        let _ = state.input_tx.send(InputCommand::TextInput { text });
                    }
                }

                EcosystemEvent::ClipboardSync {
                    mime_type,
                    payload,
                    content_hash,
                } => {
                    let computed_hash = content_hash
                        .clone()
                        .unwrap_or_else(|| clipboard_watcher::sha256_hex(payload.as_bytes()));
                    state.clipboard_history.record(
                        &mime_type,
                        &payload,
                        &computed_hash,
                        &source_device_id,
                    );
                    clipboard_watcher::apply_remote_clipboard(
                        &state.clipboard,
                        &state.last_remote_clipboard,
                        &mime_type,
                        &payload,
                        Some(&computed_hash),
                    );
                    if state.outbound_tx.send(raw_json.to_string()).is_ok() {
                        auth.skip_clipboard_syncs += 1;
                    }
                }

                EcosystemEvent::KeyAction {
                    key,
                    long_press,
                    target,
                } => {
                    let route_target = match target.as_deref() {
                        Some("tv") => Some(DeviceTarget::Tv),
                        Some("phone") => Some(DeviceTarget::Phone),
                        Some("pc") => None,
                        _ if tv_adb_bridge::is_tv_remote_key(&key) => Some(DeviceTarget::Tv),
                        _ => None,
                    };
                    if let Some(dev_target) = route_target {
                        let has_adb = tv_adb_bridge::find_serial_for_target(dev_target).is_some();
                        if has_adb {
                            if let Some(keycode) = tv_adb_bridge::tv_key_to_android_keycode(&key) {
                                let cmd = if long_press {
                                    DeviceCommand::LongPressKeyCode {
                                        target: dev_target,
                                        code: keycode,
                                    }
                                } else {
                                    DeviceCommand::KeyCode {
                                        target: dev_target,
                                        code: keycode,
                                    }
                                };
                                let _ = state.adb_tx.send(cmd);
                            }
                        } else {
                            let _ = state.outbound_tx.send(raw_json.to_string());
                        }
                        if dev_target == DeviceTarget::Tv
                            && (key.starts_with("Volume")
                                || key.starts_with("Media")
                                || key == "DpadCenter")
                        {
                            state.tv_media_refresh.notify_one();
                        }
                    } else {
                        let _ = state.input_tx.send(InputCommand::KeyAction { key });
                    }
                }

                EcosystemEvent::LaunchApp {
                    package_name,
                    target,
                    ..
                } => {
                    let dev_target = match target.as_deref() {
                        Some("phone") => DeviceTarget::Phone,
                        _ => DeviceTarget::Tv,
                    };
                    println!(
                        "[Ecosystem][{:?}] Launching app: {}",
                        dev_target, package_name
                    );
                    if tv_adb_bridge::find_serial_for_target(dev_target).is_some() {
                        let _ = state.adb_tx.send(DeviceCommand::LaunchApp {
                            target: dev_target,
                            package_name,
                        });
                    } else {
                        let _ = state.outbound_tx.send(raw_json.to_string());
                    }
                    if dev_target == DeviceTarget::Tv {
                        state.tv_media_refresh.notify_one();
                    }
                }

                EcosystemEvent::NotificationMirror {
                    notification_id,
                    package_name,
                    app_name,
                    title,
                    body,
                    category,
                    dismissed,
                    can_reply,
                    reply_label,
                } => {
                    let mut is_duplicate = false;
                    if dismissed {
                        if let Ok(mut q) = state.notifications.lock() {
                            q.retain(|item| item.notification_id != notification_id);
                        }
                    } else {
                        let content_hash = clipboard_watcher::sha256_hex(
                            format!("{}\0{}", title, body).as_bytes(),
                        );
                        let dedupe_key = format!(
                            "{}|{}|{}|{}",
                            source_device_id, notification_id, timestamp, content_hash
                        );
                        if !record_seen_notification(&state.seen_notifications, &dedupe_key) {
                            is_duplicate = true;
                        } else if let Ok(mut q) = state.notifications.lock() {
                            if let Some(latest) = q.iter().find(|item| {
                                item.device_id == source_device_id
                                    && item.notification_id == notification_id
                            }) {
                                if latest.title == title && latest.body == body {
                                    is_duplicate = true;
                                }
                            }
                            if !is_duplicate {
                                q.retain(|item| item.notification_id != notification_id);
                                if q.len() >= MAX_RECENT_NOTIFICATIONS {
                                    q.pop_back();
                                }
                                q.push_front(MirroredNotification {
                                    notification_id: notification_id.clone(),
                                    device_id: source_device_id.clone(),
                                    package_name,
                                    app_name: app_name.clone(),
                                    title: title.clone(),
                                    body: body.clone(),
                                    category,
                                    timestamp,
                                    can_reply,
                                    reply_label,
                                });
                            }
                        }
                        if !is_duplicate {
                            println!("[Ecosystem][Notify] {}: {} - {}", app_name, title, body);
                            if state.native_notify {
                                desktop_notify::notify_phone_alert(
                                    app_name,
                                    title,
                                    body,
                                    notification_id,
                                    state.device_id.clone(),
                                    state.outbound_tx.clone(),
                                );
                            }
                        }
                    }
                    if !is_duplicate {
                        let _ = state.outbound_tx.send(raw_json.to_string());
                    }
                }

                EcosystemEvent::HandoffActivity {
                    activity_type,
                    url,
                    title,
                    text,
                    auto_open,
                    position_ms,
                    target,
                } => {
                    let rewritten_url = url
                        .as_deref()
                        .map(|u| desktop_notify::apply_handoff_timestamp(u, position_ms));
                    if let Some(ref u) = rewritten_url {
                        if !desktop_notify::is_safe_web_url(u) {
                            return Some(WireEnvelope::error_reply(
                                &state.device_id,
                                E_BAD_REQUEST,
                                "Only http:// and https:// URLs are allowed for handoff",
                                msg_id,
                                false,
                            ));
                        }
                    }
                    let item = HandoffItem {
                        device_id: source_device_id.clone(),
                        activity_type: activity_type.clone(),
                        url: rewritten_url.clone(),
                        title: title.clone(),
                        text: text.clone(),
                        position_ms,
                        timestamp,
                    };
                    if let Ok(mut q) = state.handoffs.lock() {
                        if q.len() >= MAX_RECENT_HANDOFFS {
                            q.pop_back();
                        }
                        q.push_front(item);
                    }
                    if target.as_deref() == Some("tv") {
                        let relay = WireEnvelope::new(
                            state.device_id.clone(),
                            EcosystemEvent::HandoffActivity {
                                activity_type,
                                url: rewritten_url.clone(),
                                title,
                                text,
                                auto_open: true,
                                position_ms,
                                target: Some("tv".to_string()),
                            },
                        );
                        if let Ok(json) = serde_json::to_string(&relay) {
                            let _ = state.outbound_tx.send(json);
                        }
                        if let Some(u) = rewritten_url {
                            let _ = tv_adb_bridge::open_url_on_tv(&u);
                        }
                    } else if let Some(u) = rewritten_url {
                        println!("[Ecosystem][Handoff] Received URL from {}: {}", source_device_id, u);
                        if state.native_notify {
                            desktop_notify::notify_handoff_url(
                                title.unwrap_or_default(),
                                u,
                                auto_open,
                                position_ms,
                            );
                        }
                    } else if let Some(t) = text {
                        clipboard_watcher::apply_remote_clipboard(
                            &state.clipboard,
                            &state.last_remote_clipboard,
                            "text/plain",
                            &t,
                            None,
                        );
                    }
                }

                EcosystemEvent::MediaControl {
                    action,
                    volume,
                    position_ms,
                    target,
                } => {
                    if target.as_deref() == Some("tv") {
                        if let Err(err) = tv_adb_bridge::control_tv_media(
                            &action,
                            volume,
                            position_ms,
                            &state.adb_tx,
                            &state.tv_media,
                        ) {
                            eprintln!("[Ecosystem][TV] control '{}' failed: {}", action, err);
                        } else {
                            state.tv_media_refresh.notify_one();
                        }
                    } else if let Err(err) =
                        mpris_bridge::handle_media_control(&action, volume, position_ms)
                    {
                        eprintln!("[Ecosystem][MPRIS] control '{}' failed: {}", action, err);
                    }
                }

                EcosystemEvent::DeviceTelemetry {
                    device_type,
                    battery_pct,
                    charging,
                    wifi_rssi,
                    wifi_ssid,
                    storage_free_mb,
                } => {
                    let info = DeviceTelemetryInfo {
                        device_id: source_device_id.clone(),
                        device_type: device_type.clone(),
                        battery_pct: battery_pct.min(100),
                        charging,
                        wifi_rssi,
                        wifi_ssid,
                        storage_free_mb,
                        updated_at: timestamp,
                    };
                    if let Ok(mut map) = state.peer_telemetry.lock() {
                        map.insert(source_device_id.clone(), info);
                    }
                    if device_type == "phone" {
                        if battery_pct <= 15 && !charging {
                            let should_notify = state
                                .low_battery_notified
                                .lock()
                                .map(|mut set| set.insert(source_device_id.clone()))
                                .unwrap_or(false);
                            if should_notify && state.native_notify {
                                let name = state
                                    .pairing
                                    .list_peers()
                                    .into_iter()
                                    .find(|p| p.device_id == source_device_id)
                                    .map(|p| p.device_name)
                                    .unwrap_or_else(|| "Phone".to_string());
                                desktop_notify::notify_low_battery(name, battery_pct);
                            }
                        } else if battery_pct >= 25 || charging {
                            if let Ok(mut set) = state.low_battery_notified.lock() {
                                set.remove(&source_device_id);
                            }
                        }
                    }
                }

                EcosystemEvent::FindDevice {
                    action,
                    target,
                    message,
                } => {
                    if target == "pc" && action == "ring" && state.native_notify {
                        let source_label = state
                            .pairing
                            .list_peers()
                            .into_iter()
                            .find(|p| p.device_id == source_device_id)
                            .map(|p| p.device_name)
                            .unwrap_or_else(|| "Phone".to_string());
                        desktop_notify::notify_find_pc(
                            source_label,
                            message.unwrap_or_else(|| "Ping from Phone".to_string()),
                        );
                    } else {
                        let _ = state.outbound_tx.send(raw_json.to_string());
                    }
                }

                EcosystemEvent::CameraCapture {
                    action,
                    mode,
                    image_b64,
                    filename,
                    ..
                } => {
                    if action == "result" {
                        if let Some(b64) = image_b64 {
                            if let Ok(jpeg) = BASE64.decode(&b64) {
                                if jpeg.len() >= 4 && jpeg[0] == 0xFF && jpeg[1] == 0xD8 {
                                    let _ = clipboard_watcher::apply_remote_image_bytes(
                                        &state.clipboard,
                                        &state.last_remote_clipboard,
                                        &jpeg,
                                    );
                                    let raw_name = filename.unwrap_or_else(|| {
                                        let prefix = if mode == "document" { "Scan" } else { "Photo" };
                                        format!("{}_{}.jpg", prefix, timestamp)
                                    });
                                    let safe_name: String = raw_name
                                        .chars()
                                        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
                                        .collect();
                                    let final_name = if safe_name.is_empty() {
                                        format!("Capture_{}.jpg", timestamp)
                                    } else {
                                        safe_name
                                    };
                                    let dir = crate::media_server::received_dir();
                                    let _ = std::fs::create_dir_all(&dir);
                                    let mut dest = dir.join(&final_name);
                                    let mut attempt = 1u32;
                                    while dest.exists() && attempt < 100 {
                                        dest = dir.join(format!("{}_{}", attempt, final_name));
                                        attempt += 1;
                                    }
                                    if std::fs::OpenOptions::new()
                                        .write(true)
                                        .create_new(true)
                                        .open(&dest)
                                        .and_then(|mut f| f.write_all(&jpeg))
                                        .is_ok()
                                    {
                                        println!(
                                            "[Ecosystem][Capture] Saved {} ({} bytes) -> {} & copied to clipboard",
                                            mode,
                                            jpeg.len(),
                                            dest.display()
                                        );
                                        if let Ok(mut lp) = state.last_capture_path.lock() {
                                            *lp = Some(dest.to_string_lossy().to_string());
                                        }
                                        if state.native_notify {
                                            desktop_notify::notify_camera_capture(
                                                mode,
                                                final_name,
                                                dest,
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        if !state.camera.status().active {
                            state
                                .session_grants
                                .revoke_if_owner(SessionCapability::Camera, &source_device_id);
                        }
                    } else {
                        let _ = state.outbound_tx.send(raw_json.to_string());
                    }
                }

                EcosystemEvent::StorageListResponse {
                    request_id,
                    folder,
                    entries,
                    error,
                } => {
                    if let Ok(mut snap) = state.storage_snapshot.lock() {
                        *snap = Some(PhoneStorageSnapshot {
                            request_id,
                            folder,
                            entries,
                            error,
                            updated_at: timestamp,
                        });
                    }
                }

                EcosystemEvent::StorageMountStatus {
                    active,
                    protocol,
                    host,
                    port,
                    username,
                    token,
                    roots,
                    all_files_granted,
                    error,
                } => {
                    state.files_mount.update_from_phone(
                        &source_device_id,
                        Some(&auth.peer_ip),
                        active,
                        protocol,
                        host,
                        port,
                        username,
                        token,
                        roots,
                        all_files_granted,
                        error,
                    );
                }

                EcosystemEvent::TvVoiceSearch {
                    action,
                    session_id,
                    query,
                    language,
                    mic_source,
                    rms_db,
                    app_hint,
                    message,
                    ..
                } => {
                    state
                        .tv_voice
                        .handle_peer_event(
                            action,
                            session_id,
                            query,
                            language,
                            mic_source,
                            rms_db,
                            app_hint,
                            message,
                            perms.mic,
                            state.device_id.clone(),
                            state.outbound_tx.clone(),
                            state.adb_tx.clone(),
                        )
                        .await;
                }

                EcosystemEvent::TrustCircleSync {
                    circle_id,
                    circle_pubkey,
                    certificates,
                    crl_version,
                    revoked_device_ids,
                    crl_signature,
                } => {
                    let parsed_certs: Vec<crate::trust_circle::DeviceCertificate> = certificates
                        .into_iter()
                        .filter_map(|v| serde_json::from_value(v).ok())
                        .collect();
                    let payload = TrustCircleSyncPayload {
                        circle_id,
                        circle_pubkey,
                        certificates: parsed_certs,
                        crl_version,
                        revoked_device_ids,
                        crl_signature,
                    };
                    match state.trust_circle.apply_incoming_sync(&payload) {
                        Ok((revoked, changed)) => {
                            for rev_id in &revoked {
                                state.pairing.revoke_peer(rev_id);
                                state.sessions.revoke_device(rev_id);
                                state.media_registry.revoke_for_device(rev_id);
                                state.session_grants.revoke_for_device(rev_id);
                            }
                            if changed && state.outbound_tx.send(raw_json.to_string()).is_ok() {
                                auth.skip_circle_syncs += 1;
                            }
                        }
                        Err(err) => {
                            eprintln!(
                                "[Ecosystem][TrustCircle] Rejected trust_circle_sync from {}: {}",
                                source_device_id, err
                            );
                        }
                    }
                }

                EcosystemEvent::MediaState {
                    player,
                    status,
                    title,
                    artist,
                    album,
                    volume,
                    can_next,
                    can_prev,
                    target,
                    package_name,
                    position_ms,
                    duration_ms,
                    can_seek,
                    url,
                    muted,
                } => {
                    if target.as_deref() == Some("tv") {
                        let is_volume_only = player == "Android TV"
                            && status == "stopped"
                            && title.is_empty();
                        let merged_event = {
                            let mut guard = state.tv_media.lock().ok();
                            if is_volume_only {
                                if let Some(ref mut existing) = guard.as_deref_mut().and_then(|o| o.as_mut()) {
                                    if let Some(v) = volume {
                                        let clamped = v.clamp(0.0, 1.0);
                                        existing.volume = Some(clamped);
                                        if let Some(max_v) = existing.volume_max {
                                            existing.volume_index =
                                                Some((clamped * max_v as f32).round() as u32);
                                        }
                                    }
                                    if let Some(m) = muted {
                                        existing.muted = m;
                                    }
                                    Some(EcosystemEvent::MediaState {
                                        player: existing.player.clone(),
                                        status: existing.status.clone(),
                                        title: existing.title.clone(),
                                        artist: existing.artist.clone(),
                                        album: existing.album.clone(),
                                        volume: existing.volume,
                                        can_next: Some(existing.can_next),
                                        can_prev: Some(existing.can_prev),
                                        target: Some("tv".to_string()),
                                        package_name: existing.package_name.clone(),
                                        position_ms: existing.position_ms,
                                        duration_ms: existing.duration_ms,
                                        can_seek: Some(existing.can_seek),
                                        url: existing.url.clone(),
                                        muted: Some(existing.muted),
                                    })
                                } else {
                                    None
                                }
                            } else {
                                if let Some(ref mut slot) = guard.as_deref_mut() {
                                    **slot = Some(TvMediaStateInfo {
                                        target: "tv".to_string(),
                                        player: player.clone(),
                                        package_name: package_name.clone(),
                                        status: status.clone(),
                                        title: title.clone(),
                                        artist: artist.clone(),
                                        album: album.clone(),
                                        volume: volume.map(|v| v.clamp(0.0, 1.0)),
                                        volume_index: None,
                                        volume_max: Some(100),
                                        muted: muted.unwrap_or(false),
                                        position_ms,
                                        duration_ms,
                                        can_seek: can_seek.unwrap_or(false),
                                        url: url.clone(),
                                        can_next: can_next.unwrap_or(true),
                                        can_prev: can_prev.unwrap_or(true),
                                    });
                                }
                                None
                            }
                        };
                        if let Some(ev) = merged_event {
                            let env = WireEnvelope::new(state.device_id.clone(), ev);
                            if let Ok(serialized) = serde_json::to_string(&env) {
                                let _ = state.outbound_tx.send(serialized);
                            }
                        } else {
                            if let Ok(mut guard) = state.tv_media.lock() {
                                if guard.is_none() && is_volume_only {
                                    *guard = Some(TvMediaStateInfo {
                                        target: "tv".to_string(),
                                        player,
                                        package_name,
                                        status,
                                        title,
                                        artist,
                                        album,
                                        volume: volume.map(|v| v.clamp(0.0, 1.0)),
                                        volume_index: volume.map(|v| (v.clamp(0.0, 1.0) * 100.0).round() as u32),
                                        volume_max: Some(100),
                                        muted: muted.unwrap_or(false),
                                        position_ms,
                                        duration_ms,
                                        can_seek: can_seek.unwrap_or(false),
                                        url: url.clone(),
                                        can_next: can_next.unwrap_or(false),
                                        can_prev: can_prev.unwrap_or(false),
                                    });
                                }
                            }
                            let _ = state.outbound_tx.send(raw_json.to_string());
                        }
                    } else {
                        if target.as_deref() == Some("phone") {
                            if let Ok(mut guard) = state.phone_media.lock() {
                                *guard = Some(TvMediaStateInfo {
                                    target: "phone".to_string(),
                                    player: if player.is_empty() {
                                        "Phone".to_string()
                                    } else {
                                        player
                                    },
                                    package_name,
                                    status,
                                    title,
                                    artist,
                                    album,
                                    volume: volume.map(|v| v.clamp(0.0, 1.0)),
                                    volume_index: volume.map(|v| (v.clamp(0.0, 1.0) * 100.0).round() as u32),
                                    volume_max: Some(100),
                                    muted: muted.unwrap_or(false),
                                    position_ms,
                                    duration_ms,
                                    can_seek: can_seek.unwrap_or(false),
                                    url: url.clone(),
                                    can_next: can_next.unwrap_or(true),
                                    can_prev: can_prev.unwrap_or(true),
                                });
                            }
                        }
                        let _ = state.outbound_tx.send(raw_json.to_string());
                    }
                }

                EcosystemEvent::RemotePointer {
                    ref action,
                    ref target,
                    ..
                } if action == "mouse_hide" && target == "tv" => {
                    if tv_adb_bridge::find_serial_for_target(DeviceTarget::Tv).is_some() {
                        let _ = state.adb_tx.send(DeviceCommand::MouseHide {
                            target: DeviceTarget::Tv,
                        });
                    } else {
                        let _ = state.outbound_tx.send(raw_json.to_string());
                    }
                }

                EcosystemEvent::RemotePointer { .. }
                | EcosystemEvent::DeviceQuickAction { .. }
                | EcosystemEvent::StorageListRequest { .. }
                | EcosystemEvent::StorageMountControl { .. }
                | EcosystemEvent::NotificationAction { .. }
                | EcosystemEvent::AudioStreamControl { .. }
                | EcosystemEvent::MicStreamControl { .. }
                | EcosystemEvent::CameraStreamControl { .. }
                | EcosystemEvent::UniversalControlState { .. } => {
                    let _ = state.outbound_tx.send(raw_json.to_string());
                }

                EcosystemEvent::DeskInputHeartbeat {
                    active: _,
                    release_all,
                } => {
                    if release_all {
                        let _ = state.input_tx.send(InputCommand::ReleaseAll);
                    } else {
                        let _ = state.input_tx.send(InputCommand::Heartbeat);
                    }
                }

                EcosystemEvent::DeskAppsRequest {
                    request_id,
                    include_icons,
                    limit,
                } => {
                    let apps = state
                        .desk_companion
                        .enumerate_apps(include_icons, limit.unwrap_or(80) as usize);
                    let json_apps: Vec<serde_json::Value> = apps
                        .into_iter()
                        .filter_map(|a| serde_json::to_value(a).ok())
                        .collect();
                    return Some(
                        WireEnvelope::new(
                            state.device_id.clone(),
                            EcosystemEvent::DeskAppsResponse {
                                request_id,
                                apps: json_apps,
                                error: None,
                            },
                        )
                        .with_ref(msg_id),
                    );
                }

                EcosystemEvent::DeskAppLaunch { desktop_id, .. } => {
                    if let Err(err) = state.desk_companion.launch_app(&desktop_id) {
                        return Some(WireEnvelope::error_reply(
                            &state.device_id,
                            E_BAD_REQUEST,
                            &err,
                            msg_id,
                            false,
                        ));
                    }
                }

                EcosystemEvent::DeskCapture {
                    action,
                    mode,
                    copy_to_clipboard,
                } => {
                    let res = state.desk_companion.handle_capture(
                        &action,
                        &mode,
                        copy_to_clipboard,
                        &state.paste_ctx,
                    );
                    return Some(
                        WireEnvelope::new(
                            state.device_id.clone(),
                            EcosystemEvent::DeskCaptureResult {
                                action: res.action,
                                ok: res.ok,
                                recording: Some(res.recording),
                                saved_path: res.saved_path,
                                message: res.message,
                            },
                        )
                        .with_ref(msg_id),
                    );
                }

                EcosystemEvent::DeskPower { action } => {
                    if let Err(err) = state.desk_companion.handle_power(&action) {
                        return Some(WireEnvelope::error_reply(
                            &state.device_id,
                            E_BAD_REQUEST,
                            &err,
                            msg_id,
                            false,
                        ));
                    }
                }

                EcosystemEvent::DeskSignature {
                    format,
                    data_b64,
                    mode,
                } => {
                    if let Err(err) = state.desk_companion.handle_signature(
                        &format,
                        &data_b64,
                        &mode,
                        &state.paste_ctx,
                        &state.input_tx,
                    ) {
                        return Some(WireEnvelope::error_reply(
                            &state.device_id,
                            E_BAD_REQUEST,
                            &err,
                            msg_id,
                            false,
                        ));
                    }
                }

                EcosystemEvent::ThemeSync {
                    seed,
                    mode,
                    use_dynamic_color,
                    preset_id,
                } => {
                    if !matches!(mode.as_str(), "light" | "dark" | "system") {
                        return Some(WireEnvelope::error_reply(
                            &state.device_id,
                            E_BAD_REQUEST,
                            "Invalid theme_sync mode (expected light, dark, or system)",
                            msg_id,
                            false,
                        ));
                    }
                    state.set_theme_state(ThemeSyncState {
                        seed,
                        mode,
                        use_dynamic_color,
                        preset_id,
                        updated_at: now_millis(),
                        source_device_id: source_device_id.clone(),
                    });
                    if state.outbound_tx.send(raw_json.to_string()).is_ok() {
                        auth.skip_theme_syncs += 1;
                    }
                }

                EcosystemEvent::DisplayStreamControl {
                    action,
                    fps,
                    quality,
                    ..
                } => {
                    if action == "start" {
                        state.screen.start(fps, quality);
                    } else {
                        state.screen.stop();
                        state.session_grants.revoke(SessionCapability::Screen);
                    }
                }

                EcosystemEvent::CastIntent { action, .. } => {
                    if action == "stop" {
                        state.media_registry.revoke_for_device(&source_device_id);
                    }
                    let _ = state.outbound_tx.send(raw_json.to_string());
                }

                EcosystemEvent::TransferOffer {
                    transfer_id,
                    name,
                    size,
                    chunk_size,
                    ..
                } => {
                    let require_prompt = perms.effective_files_mode() == FileConsentMode::Ask
                        && state.pairing.requires_confirmation();
                    match state.transfers.register_incoming_offer(
                        &source_device_id,
                        &transfer_id,
                        &name,
                        size,
                        chunk_size,
                        require_prompt,
                    ) {
                        Ok((offset, Some(rx))) => {
                            let peer_label = state.pairing.peer_display_name(&source_device_id);
                            let display_name = crate::transfer::sanitize_filename(&name);
                            println!(
                                "[Ecosystem][Transfer] Prompting user on PC for '{}' ({} bytes) from {}",
                                display_name, size, peer_label
                            );
                            let _notify_guard = if state.native_notify {
                                Some(desktop_notify::notify_transfer_offer(
                                    transfer_id.clone(),
                                    peer_label,
                                    display_name,
                                    size,
                                    Arc::clone(&state.transfers),
                                ))
                            } else {
                                None
                            };
                            let approved = matches!(
                                tokio::time::timeout(Duration::from_secs(45), rx).await,
                                Ok(Ok(true))
                            );
                            if approved {
                                return Some(
                                    WireEnvelope::new(
                                        state.device_id.clone(),
                                        EcosystemEvent::TransferAccept {
                                            transfer_id,
                                            offset,
                                        },
                                    )
                                    .with_ref(msg_id),
                                );
                            } else {
                                state.transfers.cancel_transfer(&transfer_id, false);
                                return Some(
                                    WireEnvelope::new(
                                        state.device_id.clone(),
                                        EcosystemEvent::TransferReject {
                                            transfer_id,
                                            reason: "Transfer declined by user on PC".to_string(),
                                        },
                                    )
                                    .with_ref(msg_id),
                                );
                            }
                        }
                        Ok((offset, None)) => {
                            return Some(
                                WireEnvelope::new(
                                    state.device_id.clone(),
                                    EcosystemEvent::TransferAccept {
                                        transfer_id,
                                        offset,
                                    },
                                )
                                .with_ref(msg_id),
                            );
                        }
                        Err((err_code, reason)) => {
                            let retryable = err_code == E_BUSY;
                            return Some(WireEnvelope::error_reply(
                                &state.device_id,
                                err_code,
                                reason,
                                msg_id,
                                retryable,
                            ));
                        }
                    }
                }

                EcosystemEvent::TransferCancel { transfer_id, .. } => {
                    state.transfers.cancel_transfer(&transfer_id, true);
                }

                EcosystemEvent::TransferDone {
                    transfer_id,
                    total_bytes,
                    sha256,
                } => {
                    match state.transfers.finalize_upload(
                        &source_device_id,
                        &transfer_id,
                        total_bytes,
                        &sha256,
                    ) {
                        Ok((saved_name, saved_path)) => {
                            println!(
                                "[Ecosystem][Transfer] Verified & saved '{}' ({} bytes) -> {}",
                                saved_name,
                                total_bytes,
                                saved_path.display()
                            );
                            if state.native_notify {
                                desktop_notify::notify_file_received(saved_name, saved_path);
                            }
                            return Some(
                                WireEnvelope::new(
                                    state.device_id.clone(),
                                    EcosystemEvent::TransferDone {
                                        transfer_id,
                                        total_bytes,
                                        sha256,
                                    },
                                )
                                .with_ref(msg_id),
                            );
                        }
                        Err(reason) => {
                            return Some(WireEnvelope::error_reply(
                                &state.device_id,
                                E_BAD_REQUEST,
                                reason,
                                msg_id,
                                true,
                            ));
                        }
                    }
                }

                _ => {
                    return Some(WireEnvelope::error_reply(
                        &state.device_id,
                        E_UNSUPPORTED_TYPE,
                        "Unsupported event on control channel",
                        msg_id,
                        false,
                    ));
                }
            }
        }
    }

    seq.map(|ack_seq| {
        WireEnvelope::new(
            state.device_id.clone(),
            EcosystemEvent::Ack {
                ack_seq,
                status: "ok".to_string(),
                error: None,
            },
        )
        .with_ref(msg_id)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pairing::verify_ed25519_signature;
    use crate::transfer::sha256_file;
    use crate::secure_channel::server_handshake_transcript;
    use ed25519_dalek::{Signer, SigningKey};
    use rand::rngs::OsRng;
    use sha2::{Digest, Sha256};
    use tokio_tungstenite::connect_async;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use uuid::Uuid;

    fn test_state() -> (
        Arc<ServiceState>,
        mpsc::UnboundedReceiver<InputCommand>,
        mpsc::UnboundedReceiver<DeviceCommand>,
        std::path::PathBuf,
    ) {
        let dir = std::env::temp_dir().join(format!("eco-ws-test-{}", Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&dir);
        let pairing = Arc::new(PairingManager::new_in_dir(dir.join("cfg")));
        let sessions = Arc::new(SessionTokenStore::new());
        let (state, input_rx, adb_rx) =
            ServiceState::new_dry_run(pairing, sessions, dir.join("downloads"));
        (Arc::new(state), input_rx, adb_rx, dir)
    }

    async fn client_handshake_v11(
        ws: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        client_id: &str,
        client_caps: Vec<String>,
    ) -> SecureChannel {
        let beacon: WireEnvelope =
            serde_json::from_str(&ws.next().await.unwrap().unwrap().into_text().unwrap()).unwrap();
        assert!(matches!(beacon.event, EcosystemEvent::DiscoveryBeacon { .. }));

        let challenge: WireEnvelope =
            serde_json::from_str(&ws.next().await.unwrap().unwrap().into_text().unwrap()).unwrap();
        let (nonce_b64, srv_eph_b64, srv_pub_b64, srv_sig_b64, srv_proto, srv_caps) =
            match challenge.event {
                EcosystemEvent::AuthChallenge {
                    nonce,
                    ephemeral_pubkey,
                    server_pubkey,
                    server_signature,
                    proto,
                    caps,
                    ..
                } => (nonce, ephemeral_pubkey, server_pubkey, server_signature, proto, caps),
                other => panic!("expected auth_challenge, got {:?}", other),
            };

        let srv_nonce: [u8; 32] = BASE64.decode(&nonce_b64).unwrap().try_into().unwrap();
        let srv_eph_pub: [u8; 32] = BASE64.decode(&srv_eph_b64).unwrap().try_into().unwrap();
        let srv_ed_pub: [u8; 32] = BASE64.decode(&srv_pub_b64).unwrap().try_into().unwrap();
        let srv_hh = hello_caps_hash(
            srv_proto.expect("server proto"),
            &srv_caps.expect("server caps"),
        );

        let transcript = server_handshake_transcript(
            &challenge.device_id,
            &srv_nonce,
            &srv_eph_pub,
            Some(&srv_hh),
        );
        verify_ed25519_signature(&srv_pub_b64, &transcript, &srv_sig_b64)
            .expect("server mutual-auth signature with hello_hash must verify");

        let cli_eph = EphemeralKeypair::generate();
        let cli_nonce = generate_challenge_nonce();
        let cli_hh = hello_caps_hash(ProtocolVersion::CURRENT, &client_caps);
        let kex = WireEnvelope::new(
            client_id,
            EcosystemEvent::KeyExchange {
                ephemeral_pubkey: cli_eph.public_b64(),
                client_nonce: BASE64.encode(cli_nonce),
                proto: Some(ProtocolVersion::CURRENT),
                caps: Some(client_caps),
                app_version: Some("0.5.0".into()),
            },
        );
        ws.send(Message::Text(serde_json::to_string(&kex).unwrap()))
            .await
            .unwrap();

        cli_eph
            .derive_channel(
                false,
                &challenge.device_id,
                &srv_ed_pub,
                &srv_nonce,
                &cli_nonce,
                &srv_eph_pub,
                Some(&srv_hh),
                Some(&cli_hh),
            )
            .unwrap()
    }

    async fn send_enc(
        ws: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        ch: &mut SecureChannel,
        env: &WireEnvelope,
    ) {
        let pt = serde_json::to_string(env).unwrap();
        let wrapped = wrap_encrypted_envelope(&env.device_id, ch, &pt).unwrap();
        ws.send(Message::Text(wrapped)).await.unwrap();
    }

    async fn recv_enc(
        ws: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        ch: &mut SecureChannel,
    ) -> WireEnvelope {
        let outer: WireEnvelope =
            serde_json::from_str(&ws.next().await.unwrap().unwrap().into_text().unwrap()).unwrap();
        let (counter, ciphertext) = match outer.event {
            EcosystemEvent::EncryptedFrame {
                counter,
                ciphertext,
            } => (counter, ciphertext),
            other => panic!("expected encrypted_frame, got {:?}", other),
        };
        let pt = ch.decrypt_text(counter, &ciphertext).unwrap();
        serde_json::from_str(&pt).unwrap()
    }

    #[tokio::test]
    async fn future_major_version_gets_e_protocol_version_and_closes() {
        let (state, _input_rx, _adb_rx, dir) = test_state();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server_state = Arc::clone(&state);
        tokio::spawn(async move {
            if let Ok((stream, peer_addr)) = listener.accept().await {
                let _ = handle_connection(stream, peer_addr, server_state, None).await;
            }
        });

        let (mut ws, _) = connect_async(format!("ws://{}/", addr)).await.unwrap();
        let _beacon = ws.next().await;
        let _challenge = ws.next().await;

        let cli_eph = EphemeralKeypair::generate();
        let kex = WireEnvelope::new(
            "future-client",
            EcosystemEvent::KeyExchange {
                ephemeral_pubkey: cli_eph.public_b64(),
                client_nonce: BASE64.encode(generate_challenge_nonce()),
                proto: Some(ProtocolVersion { major: 2, minor: 0 }),
                caps: Some(vec!["input".into()]),
                app_version: Some("2.0.0".into()),
            },
        );
        ws.send(Message::Text(serde_json::to_string(&kex).unwrap()))
            .await
            .unwrap();

        let err_env: WireEnvelope =
            serde_json::from_str(&ws.next().await.unwrap().unwrap().into_text().unwrap()).unwrap();
        assert!(matches!(
            err_env.event,
            EcosystemEvent::Error {
                ref code,
                ref supported_range,
                ..
            } if code == E_PROTOCOL_VERSION && supported_range.as_deref() == Some(SUPPORTED_PROTOCOL_RANGE)
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn encrypted_two_channel_file_transfer_and_resume_roundtrip() {
        let (state, _input_rx, _adb_rx, dir) = test_state();
        state.pairing.set_require_confirmation(false);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server_state = Arc::clone(&state);
        tokio::spawn(async move {
            loop {
                if let Ok((stream, peer_addr)) = listener.accept().await {
                    let st = Arc::clone(&server_state);
                    tokio::spawn(async move {
                        let _ = handle_connection(stream, peer_addr, st, None).await;
                    });
                }
            }
        });

        // Pair a phone on control socket
        let pin = state.pairing.enable_pairing_mode(120);
        let client_key = SigningKey::generate(&mut OsRng);
        let pub_b64 = BASE64.encode(client_key.verifying_key().to_bytes());

        let (mut ctrl_ws, _) = connect_async(format!("ws://{}/", addr)).await.unwrap();
        let mut ctrl_ch = client_handshake_v11(
            &mut ctrl_ws,
            "phone-xfer",
            vec!["input".into(), "files.v2".into()],
        )
        .await;

        let pair_req = WireEnvelope::new(
            "phone-xfer",
            EcosystemEvent::PairRequest {
                pin,
                device_name: "Pixel".into(),
                device_type: "phone".into(),
                public_key: pub_b64,
                signature: BASE64.encode(client_key.sign(ctrl_ch.channel_binding()).to_bytes()),
            },
        );
        send_enc(&mut ctrl_ws, &mut ctrl_ch, &pair_req).await;
        let pair_resp = recv_enc(&mut ctrl_ws, &mut ctrl_ch).await;
        assert!(matches!(
            pair_resp.event,
            EcosystemEvent::PairResponse { accepted: true, .. }
        ));

        // Offer a 600 KiB file
        let file_bytes: Vec<u8> = (0..(600 * 1024)).map(|i| (i % 251) as u8).collect();
        let expected_sha = hex::encode(Sha256::digest(&file_bytes));
        let offer = WireEnvelope::new(
            "phone-xfer",
            EcosystemEvent::TransferOffer {
                transfer_id: "tx-e2e-1".into(),
                name: "../secret/photo.bin".into(),
                size: file_bytes.len() as u64,
                chunk_size: 256 * 1024,
                direction: "upload".into(),
            },
        );
        send_enc(&mut ctrl_ws, &mut ctrl_ch, &offer).await;
        let accept = recv_enc(&mut ctrl_ws, &mut ctrl_ch).await;
        assert!(matches!(
            accept.event,
            EcosystemEvent::TransferAccept { offset: 0, .. }
        ));

        // Open bulk socket #1, send first 256 KiB chunk, then cut connection mid-transfer!
        {
            let (mut bulk1, _) = connect_async(format!("ws://{}/", addr)).await.unwrap();
            let mut bch1 =
                client_handshake_v11(&mut bulk1, "phone-xfer", vec!["files.v2".into()]).await;
            let auth_env = WireEnvelope::new(
                "phone-xfer",
                EcosystemEvent::AuthResponse {
                    signature: BASE64.encode(client_key.sign(bch1.channel_binding()).to_bytes()),
                    device_cert: None,
                },
            );
            send_enc(&mut bulk1, &mut bch1, &auth_env).await;
            let auth_res = recv_enc(&mut bulk1, &mut bch1).await;
            assert!(matches!(
                auth_res.event,
                EcosystemEvent::AuthResult { authenticated: true, .. }
            ));

            let open_env = WireEnvelope::new(
                "phone-xfer",
                EcosystemEvent::TransferOpen {
                    transfer_id: "tx-e2e-1".into(),
                    direction: "upload".into(),
                    offset: 0,
                },
            );
            send_enc(&mut bulk1, &mut bch1, &open_env).await;
            let _open_ack = recv_enc(&mut bulk1, &mut bch1).await;

            let (c, ct) = bch1.seal_bytes(&file_bytes[..256 * 1024]).unwrap();
            let mut bin = Vec::with_capacity(4 + ct.len());
            bin.extend_from_slice(&(c as u32).to_be_bytes());
            bin.extend_from_slice(&ct);
            bulk1.send(Message::Binary(bin)).await.unwrap();
            tokio::time::sleep(Duration::from_millis(40)).await;
            let _ = bulk1.close(None).await;
        }

        // Re-offer on control socket -> server reports resume offset 256 KiB!
        tokio::time::sleep(Duration::from_millis(40)).await;
        send_enc(&mut ctrl_ws, &mut ctrl_ch, &offer).await;
        let accept2 = recv_enc(&mut ctrl_ws, &mut ctrl_ch).await;
        let resume_offset = match accept2.event {
            EcosystemEvent::TransferAccept { offset, .. } => offset,
            other => panic!("expected transfer_accept with resume offset, got {:?}", other),
        };
        assert_eq!(resume_offset, 256 * 1024);

        // Open bulk socket #2, stream remaining bytes from resume_offset, finalize & verify SHA-256!
        let (mut bulk2, _) = connect_async(format!("ws://{}/", addr)).await.unwrap();
        let mut bch2 =
            client_handshake_v11(&mut bulk2, "phone-xfer", vec!["files.v2".into()]).await;
        let auth_env2 = WireEnvelope::new(
            "phone-xfer",
            EcosystemEvent::AuthResponse {
                signature: BASE64.encode(client_key.sign(bch2.channel_binding()).to_bytes()),
                device_cert: None,
            },
        );
        send_enc(&mut bulk2, &mut bch2, &auth_env2).await;
        let _ = recv_enc(&mut bulk2, &mut bch2).await;

        let open_env2 = WireEnvelope::new(
            "phone-xfer",
            EcosystemEvent::TransferOpen {
                transfer_id: "tx-e2e-1".into(),
                direction: "upload".into(),
                offset: resume_offset,
            },
        );
        send_enc(&mut bulk2, &mut bch2, &open_env2).await;
        let _ = recv_enc(&mut bulk2, &mut bch2).await;

        for chunk in file_bytes[resume_offset as usize..].chunks(256 * 1024) {
            let (c, ct) = bch2.seal_bytes(chunk).unwrap();
            let mut bin = Vec::with_capacity(4 + ct.len());
            bin.extend_from_slice(&(c as u32).to_be_bytes());
            bin.extend_from_slice(&ct);
            bulk2.send(Message::Binary(bin)).await.unwrap();
        }

        let done_env = WireEnvelope::new(
            "phone-xfer",
            EcosystemEvent::TransferDone {
                transfer_id: "tx-e2e-1".into(),
                total_bytes: file_bytes.len() as u64,
                sha256: expected_sha.clone(),
            },
        );
        send_enc(&mut bulk2, &mut bch2, &done_env).await;
        let done_reply = recv_enc(&mut bulk2, &mut bch2).await;
        assert!(matches!(
            done_reply.event,
            EcosystemEvent::TransferDone { ref sha256, .. } if sha256 == &expected_sha
        ));

        let saved = dir.join("downloads").join("photo.bin");
        assert!(saved.is_file());
        assert_eq!(sha256_file(&saved).unwrap(), expected_sha);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn browser_origin_header_is_rejected_with_403() {
        let (state, _input_rx, _adb_rx, dir) = test_state();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server_state = Arc::clone(&state);
        tokio::spawn(async move {
            if let Ok((stream, peer_addr)) = listener.accept().await {
                let _ = handle_connection(stream, peer_addr, server_state, None).await;
            }
        });

        let mut req = format!("ws://{}/", addr).into_client_request().unwrap();
        req.headers_mut()
            .insert("Origin", "https://evil.example".parse().unwrap());
        let err = connect_async(req)
            .await
            .expect_err("Browser origin must be rejected");
        assert!(format!("{:?}", err).contains("403"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    async fn pair_test_peer(
        addr: SocketAddr,
        device_id: &str,
        device_name: &str,
        device_type: &str,
        pin: &str,
    ) -> (
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        SecureChannel,
        SigningKey,
    ) {
        let client_key = SigningKey::generate(&mut OsRng);
        let pub_b64 = BASE64.encode(client_key.verifying_key().to_bytes());
        let (mut ws, _) = connect_async(format!("ws://{}/", addr)).await.unwrap();
        let mut ch = client_handshake_v11(
            &mut ws,
            device_id,
            vec!["input".into(), "storage_browser".into(), "tv_voice_search".into()],
        )
        .await;
        let pair_req = WireEnvelope::new(
            device_id,
            EcosystemEvent::PairRequest {
                pin: pin.to_string(),
                device_name: device_name.into(),
                device_type: device_type.into(),
                public_key: pub_b64,
                signature: BASE64.encode(client_key.sign(ch.channel_binding()).to_bytes()),
            },
        );
        send_enc(&mut ws, &mut ch, &pair_req).await;
        let pair_resp = recv_enc(&mut ws, &mut ch).await;
        assert!(matches!(
            pair_resp.event,
            EcosystemEvent::PairResponse { accepted: true, .. }
        ));
        (ws, ch, client_key)
    }

    async fn auth_test_peer(
        addr: SocketAddr,
        device_id: &str,
        client_key: &SigningKey,
    ) -> (
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        SecureChannel,
    ) {
        let (mut ws, _) = connect_async(format!("ws://{}/", addr)).await.unwrap();
        let mut ch = client_handshake_v11(
            &mut ws,
            device_id,
            vec!["input".into(), "storage_browser".into(), "tv_voice_search".into()],
        )
        .await;
        let auth_env = WireEnvelope::new(
            device_id,
            EcosystemEvent::AuthResponse {
                signature: BASE64.encode(client_key.sign(ch.channel_binding()).to_bytes()),
                device_cert: None,
            },
        );
        send_enc(&mut ws, &mut ch, &auth_env).await;
        let res = recv_enc(&mut ws, &mut ch).await;
        assert!(matches!(
            res.event,
            EcosystemEvent::AuthResult { authenticated: true, .. }
        ));
        (ws, ch)
    }

    #[tokio::test]
    async fn session_grant_store_is_device_scoped_and_revokes_cleanly() {
        let (state, _input_rx, _adb_rx, dir) = test_state();
        state.pairing.set_require_confirmation(false);
        let pin = state.pairing.enable_pairing_mode(120);
        let k1 = SigningKey::generate(&mut OsRng);
        let k2 = SigningKey::generate(&mut OsRng);
        state.pairing.commit_paired_peer(
            "phone-1".into(),
            "Pixel 1".into(),
            "phone".into(),
            BASE64.encode(k1.verifying_key().to_bytes()),
            "fp1".into(),
            1,
            crate::pairing::PeerPermissions::default(),
            None,
        );
        state.pairing.commit_paired_peer(
            "phone-2".into(),
            "Pixel 2".into(),
            "phone".into(),
            BASE64.encode(k2.verifying_key().to_bytes()),
            "fp2".into(),
            2,
            crate::pairing::PeerPermissions::default(),
            None,
        );
        let _ = pin;

        // With 2 offline paired phones and no explicit ID, resolution refuses ambiguity
        assert!(state.resolve_session_target(None, Some("phone")).is_err());
        // With 1 connected phone, auto-resolves unambiguously
        state.on_peer_connected("phone-1");
        assert_eq!(
            state.resolve_session_target(None, Some("phone")).as_deref(),
            Ok("phone-1")
        );
        // Explicit selection wins
        assert_eq!(
            state
                .resolve_session_target(Some("phone-2"), Some("phone"))
                .as_deref(),
            Ok("phone-2")
        );
        // Unknown explicit peer is rejected
        assert!(state
            .resolve_session_target(Some("unknown"), Some("phone"))
            .is_err());

        // Per-device session grant isolation + owner-checked revocation
        state.session_grants.grant(SessionCapability::Camera, "phone-1");
        state.session_grants.grant(SessionCapability::Mic, "phone-2");
        assert!(state
            .session_grants
            .is_granted_to(SessionCapability::Camera, "phone-1"));
        assert!(!state
            .session_grants
            .is_granted_to(SessionCapability::Camera, "phone-2"));
        state
            .session_grants
            .revoke_if_owner(SessionCapability::Camera, "phone-2");
        assert!(state
            .session_grants
            .is_granted_to(SessionCapability::Camera, "phone-1"));

        state.on_peer_connected("phone-1"); // refcount = 2
        assert!(!state.on_peer_disconnected("phone-1"));
        assert!(state.on_peer_disconnected("phone-1"));
        state.session_grants.revoke_for_device("phone-1");
        assert!(!state
            .session_grants
            .is_granted_to(SessionCapability::Camera, "phone-1"));
        assert!(state
            .session_grants
            .is_granted_to(SessionCapability::Mic, "phone-2"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn session_grant_for_peer_a_blocks_peer_b_on_all_streams_and_storage() {
        let (state, _input_rx, _adb_rx, dir) = test_state();
        state.pairing.set_require_confirmation(false);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server_state = Arc::clone(&state);
        tokio::spawn(async move {
            loop {
                if let Ok((stream, peer_addr)) = listener.accept().await {
                    let st = Arc::clone(&server_state);
                    tokio::spawn(async move {
                        let _ = handle_connection(stream, peer_addr, st, None).await;
                    });
                }
            }
        });

        let pin_a = state.pairing.enable_pairing_mode(120);
        let (mut ws_a, mut ch_a, key_a) =
            pair_test_peer(addr, "phone-a", "Pixel A", "phone", &pin_a).await;
        let pin_b = state.pairing.enable_pairing_mode(120);
        let (mut ws_b, mut ch_b, key_b) =
            pair_test_peer(addr, "phone-b", "Pixel B", "phone", &pin_b).await;

        // Simulate global screen active while session grants belong strictly to phone-a
        state.screen.set_active_for_test(true);
        state.session_grants.grant(SessionCapability::Screen, "phone-a");
        state.session_grants.grant(SessionCapability::Camera, "phone-a");
        state.session_grants.grant(SessionCapability::Mic, "phone-a");
        state.session_grants.grant(SessionCapability::Audio, "phone-a");
        state.session_grants.grant(SessionCapability::Storage, "phone-a");

        for (seq_idx, kind) in ["screen_out", "camera_in", "mic_in", "audio_out"]
            .iter()
            .enumerate()
        {
            // Each denied stream_open closes that socket intentionally, so connect fresh per stream check
            let (mut sb, mut sc) = auth_test_peer(addr, "phone-b", &key_b).await;
            let mut req = WireEnvelope::new(
                "phone-b",
                EcosystemEvent::StreamOpen {
                    stream_kind: (*kind).to_string(),
                    sample_rate: None,
                    channels: None,
                    width: None,
                    height: None,
                    fps: None,
                    rotation: None,
                    mirror: None,
                    token: None,
                    codec: None,
                },
            );
            req.seq = Some((seq_idx + 1) as u64);
            send_enc(&mut sb, &mut sc, &req).await;
            let resp = recv_enc(&mut sb, &mut sc).await;
            let expected_reason = match *kind {
                "screen_out" => "permission_denied:screen",
                "camera_in" => "permission_denied:camera",
                "mic_in" => "permission_denied:mic",
                _ => "permission_denied:audio",
            };
            assert!(
                matches!(
                    resp.event,
                    EcosystemEvent::Error { ref code, ref message, .. }
                        if code == E_FORBIDDEN && message == expected_reason
                ),
                "peer B must not attach to {}, got {:?}",
                kind,
                resp.event
            );
        }

        // Peer B must also be blocked from Peer A's temporary storage & screen stop controls
        let mut st_req_b = WireEnvelope::new(
            "phone-b",
            EcosystemEvent::StorageListRequest {
                request_id: "req-b".into(),
                action: "list".into(),
                folder: "camera".into(),
                rel_path: None,
                limit: Some(10),
            },
        );
        st_req_b.seq = Some(50);
        send_enc(&mut ws_b, &mut ch_b, &st_req_b).await;
        let st_resp_b = recv_enc(&mut ws_b, &mut ch_b).await;
        assert!(matches!(
            st_resp_b.event,
            EcosystemEvent::Ack { ref status, error: Some(ref err), .. }
                if status == "error" && err == "permission_denied:storage"
        ));

        let mut stop_screen_b = WireEnvelope::new(
            "phone-b",
            EcosystemEvent::DisplayStreamControl {
                action: "stop".into(),
                fps: 30,
                quality: 75,
                codec: None,
            },
        );
        stop_screen_b.seq = Some(51);
        send_enc(&mut ws_b, &mut ch_b, &stop_screen_b).await;
        let stop_screen_resp_b = recv_enc(&mut ws_b, &mut ch_b).await;
        assert!(matches!(
            stop_screen_resp_b.event,
            EcosystemEvent::Ack { ref status, error: Some(ref err), .. }
                if status == "error" && err == "permission_denied:screen"
        ));

        // Peer A (the bound grantee) IS permitted for both storage and mic_in stream
        let mut st_req_a = WireEnvelope::new(
            "phone-a",
            EcosystemEvent::StorageListRequest {
                request_id: "req-a".into(),
                action: "list".into(),
                folder: "camera".into(),
                rel_path: None,
                limit: Some(10),
            },
        );
        st_req_a.seq = Some(60);
        send_enc(&mut ws_a, &mut ch_a, &st_req_a).await;
        let st_resp_a = recv_enc(&mut ws_a, &mut ch_a).await;
        assert!(matches!(
            st_resp_a.event,
            EcosystemEvent::Ack { ref status, .. } if status == "ok"
        ));

        let (mut sa, mut ca) = auth_test_peer(addr, "phone-a", &key_a).await;
        let mut mic_open_a = WireEnvelope::new(
            "phone-a",
            EcosystemEvent::StreamOpen {
                stream_kind: "mic_in".into(),
                sample_rate: None,
                channels: None,
                width: None,
                height: None,
                fps: None,
                rotation: None,
                mirror: None,
                token: None,
                codec: None,
            },
        );
        mic_open_a.seq = Some(61);
        send_enc(&mut sa, &mut ca, &mic_open_a).await;
        let mic_resp_a = recv_enc(&mut sa, &mut ca).await;
        assert!(matches!(
            mic_resp_a.event,
            EcosystemEvent::Ack { ref status, .. } if status == "ok"
        ));

        state.mic.end_incoming_stream();
        state.screen.set_active_for_test(false);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn tv_voice_search_pc_mic_requires_mic_permission() {
        let (state, _input_rx, _adb_rx, dir) = test_state();
        state.pairing.set_require_confirmation(false);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server_state = Arc::clone(&state);
        tokio::spawn(async move {
            loop {
                if let Ok((stream, peer_addr)) = listener.accept().await {
                    let st = Arc::clone(&server_state);
                    tokio::spawn(async move {
                        let _ = handle_connection(stream, peer_addr, st, None).await;
                    });
                }
            }
        });

        let pin = state.pairing.enable_pairing_mode(120);
        let (mut ws, mut ch, _key) =
            pair_test_peer(addr, "phone-v", "Pixel V", "phone", &pin).await;

        // Default paired phone has input=true, mic=false
        for (idx, (action, mic_source)) in [
            ("start_pc_mic", None),
            ("listen", Some("pc")),
        ]
        .into_iter()
        .enumerate()
        {
            let mut req = WireEnvelope::new(
                "phone-v",
                EcosystemEvent::TvVoiceSearch {
                    action: action.into(),
                    session_id: None,
                    query: None,
                    language: None,
                    mic_source: mic_source.map(str::to_string),
                    rms_db: None,
                    audio_pcm_b64: None,
                    sample_rate: None,
                    app_hint: None,
                    message: None,
                },
            );
            req.seq = Some((idx + 1) as u64);
            send_enc(&mut ws, &mut ch, &req).await;
            let resp = recv_enc(&mut ws, &mut ch).await;
            assert!(
                matches!(
                    resp.event,
                    EcosystemEvent::Ack { ref status, error: Some(ref err), .. }
                        if status == "error" && err == "permission_denied:mic"
                ),
                "action={} without mic perm must fail, got {:?}",
                action,
                resp.event
            );
        }

        // Sending a phone-recognized transcript ("submit") only requires input permission
        let mut submit_req = WireEnvelope::new(
            "phone-v",
            EcosystemEvent::TvVoiceSearch {
                action: "submit".into(),
                session_id: None,
                query: Some("test documentary".into()),
                language: None,
                mic_source: Some("phone".into()),
                rms_db: Some(-18.0),
                audio_pcm_b64: None,
                sample_rate: None,
                app_hint: None,
                message: None,
            },
        );
        submit_req.seq = Some(3);
        send_enc(&mut ws, &mut ch, &submit_req).await;
        let submit_resp = recv_enc(&mut ws, &mut ch).await;
        assert!(matches!(
            submit_resp.event,
            EcosystemEvent::Ack { ref status, .. } if status == "ok"
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn trust_circle_certificate_authenticates_unpaired_peer_with_least_privilege() {
        let (state, _input_rx, _adb_rx, dir) = test_state();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server_state = Arc::clone(&state);
        tokio::spawn(async move {
            loop {
                if let Ok((stream, peer_addr)) = listener.accept().await {
                    let st = Arc::clone(&server_state);
                    tokio::spawn(async move {
                        let _ = handle_connection(stream, peer_addr, st, None).await;
                    });
                }
            }
        });

        let client_key = SigningKey::generate(&mut OsRng);
        let pub_b64 = BASE64.encode(client_key.verifying_key().to_bytes());
        // Issue circle cert without calling commit_paired_peer!
        let cert = state.trust_circle.issue_certificate(
            "phone-circle-1",
            "Circle Pixel",
            "phone",
            &pub_b64,
        );
        assert!(!state.pairing.is_trusted("phone-circle-1"));

        let (mut ws, _) = connect_async(format!("ws://{}/", addr)).await.unwrap();
        let _beacon = ws.next().await.unwrap().unwrap();
        let chal_env: WireEnvelope =
            serde_json::from_str(&ws.next().await.unwrap().unwrap().into_text().unwrap()).unwrap();
        let (srv_nonce, srv_eph_pub, srv_pub_b64, srv_hh, srv_cert) = match chal_env.event {
            EcosystemEvent::AuthChallenge {
                nonce,
                ephemeral_pubkey,
                server_pubkey,
                proto,
                caps,
                device_cert,
                ..
            } => (
                BASE64.decode(nonce).unwrap(),
                BASE64.decode(ephemeral_pubkey).unwrap(),
                server_pubkey,
                hello_caps_hash(proto.unwrap(), &caps.unwrap()),
                device_cert.expect("server must present its circle certificate"),
            ),
            other => panic!("expected auth_challenge, got {:?}", other),
        };
        assert_eq!(srv_cert.circle_pubkey, state.trust_circle.circle_pubkey());
        assert_eq!(srv_cert.device_id, state.device_id);

        let cli_eph = EphemeralKeypair::generate();
        let cli_nonce = generate_challenge_nonce();
        let caps = vec!["input".to_string(), "trust_circle".to_string()];
        let cli_hh = hello_caps_hash(ProtocolVersion::CURRENT, &caps);
        let kex = WireEnvelope::new(
            "phone-circle-1",
            EcosystemEvent::KeyExchange {
                ephemeral_pubkey: cli_eph.public_b64(),
                client_nonce: BASE64.encode(cli_nonce),
                proto: Some(ProtocolVersion::CURRENT),
                caps: Some(caps),
                app_version: Some("1.7.0".into()),
            },
        );
        ws.send(Message::Text(serde_json::to_string(&kex).unwrap()))
            .await
            .unwrap();
        let srv_ed_pub: [u8; 32] = BASE64.decode(&srv_pub_b64).unwrap().try_into().unwrap();
        let mut ch = cli_eph
            .derive_channel(
                false,
                &chal_env.device_id,
                &srv_ed_pub,
                &srv_nonce.try_into().unwrap(),
                &cli_nonce,
                &srv_eph_pub.try_into().unwrap(),
                Some(&srv_hh),
                Some(&cli_hh),
            )
            .unwrap();

        let auth_env = WireEnvelope::new(
            "phone-circle-1",
            EcosystemEvent::AuthResponse {
                signature: BASE64.encode(client_key.sign(ch.channel_binding()).to_bytes()),
                device_cert: Some(cert),
            },
        );
        send_enc(&mut ws, &mut ch, &auth_env).await;
        let auth_res = recv_enc(&mut ws, &mut ch).await;
        assert!(matches!(
            auth_res.event,
            EcosystemEvent::AuthResult { authenticated: true, .. }
        ));

        let admitted = state
            .pairing
            .peer_permissions("phone-circle-1")
            .expect("circle peer admitted with default least-privilege perms");
        assert!(!admitted.screen && !admitted.camera && !admitted.mic && !admitted.storage);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn trust_circle_crl_revocation_blocks_certificate_and_pairwise_auth() {
        let (state, _input_rx, _adb_rx, dir) = test_state();
        state.pairing.set_require_confirmation(false);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server_state = Arc::clone(&state);
        tokio::spawn(async move {
            loop {
                if let Ok((stream, peer_addr)) = listener.accept().await {
                    let st = Arc::clone(&server_state);
                    tokio::spawn(async move {
                        let _ = handle_connection(stream, peer_addr, st, None).await;
                    });
                }
            }
        });

        let pin = state.pairing.enable_pairing_mode(120);
        let (mut _ws_tv, mut _ch_tv, key_tv) =
            pair_test_peer(addr, "tv-circle", "Living TV", "tv", &pin).await;
        let tv_cert = state
            .trust_circle
            .certificate_for("tv-circle")
            .expect("pairing must auto-issue trust circle certificate");

        // Revoke via Trust Circle CRL (even though tv-circle was paired pairwise)
        let crl_payload = state.trust_circle.revoke_member("tv-circle");
        assert!(crl_payload.revoked_device_ids.contains(&"tv-circle".to_string()));
        state.pairing.revoke_peer("tv-circle");

        let (mut ws2, _) = connect_async(format!("ws://{}/", addr)).await.unwrap();
        let mut ch2 = client_handshake_v11(&mut ws2, "tv-circle", vec!["input".into()]).await;
        let auth_env = WireEnvelope::new(
            "tv-circle",
            EcosystemEvent::AuthResponse {
                signature: BASE64.encode(key_tv.sign(ch2.channel_binding()).to_bytes()),
                device_cert: Some(tv_cert),
            },
        );
        send_enc(&mut ws2, &mut ch2, &auth_env).await;
        let auth_res = recv_enc(&mut ws2, &mut ch2).await;
        assert!(matches!(
            auth_res.event,
            EcosystemEvent::AuthResult { authenticated: false, reason: Some(ref r), .. }
                if r.contains("revoked")
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn restored_trust_circle_backup_authenticates_existing_member_on_new_pc() {
        let (src_state, _ir1, _ar1, src_dir) = test_state();
        let phone_key = SigningKey::generate(&mut OsRng);
        let phone_pub = BASE64.encode(phone_key.verifying_key().to_bytes());
        let phone_cert = src_state.trust_circle.issue_certificate(
            "phone-backup-1",
            "My Pixel",
            "phone",
            &phone_pub,
        );
        let backup = src_state
            .trust_circle
            .export_encrypted_backup("recovery passphrase 99")
            .unwrap();

        // Brand-new PC with completely different identity keys imports the encrypted backup
        let (dst_state, _ir2, _ar2, dst_dir) = test_state();
        dst_state
            .trust_circle
            .import_encrypted_backup(
                &backup,
                "recovery passphrase 99",
                &dst_state.device_id,
                &dst_state.device_name,
                &dst_state.pairing.public_key_b64(),
            )
            .unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_state = Arc::clone(&dst_state);
        tokio::spawn(async move {
            loop {
                if let Ok((stream, peer_addr)) = listener.accept().await {
                    let st = Arc::clone(&server_state);
                    tokio::spawn(async move {
                        let _ = handle_connection(stream, peer_addr, st, None).await;
                    });
                }
            }
        });

        let (mut ws, _) = connect_async(format!("ws://{}/", addr)).await.unwrap();
        let mut ch = client_handshake_v11(&mut ws, "phone-backup-1", vec!["input".into()]).await;
        let auth_env = WireEnvelope::new(
            "phone-backup-1",
            EcosystemEvent::AuthResponse {
                signature: BASE64.encode(phone_key.sign(ch.channel_binding()).to_bytes()),
                device_cert: Some(phone_cert),
            },
        );
        send_enc(&mut ws, &mut ch, &auth_env).await;
        let auth_res = recv_enc(&mut ws, &mut ch).await;
        assert!(matches!(
            auth_res.event,
            EcosystemEvent::AuthResult { authenticated: true, .. }
        ));

        let _ = std::fs::remove_dir_all(&src_dir);
        let _ = std::fs::remove_dir_all(&dst_dir);
    }

    #[tokio::test]
    async fn theme_sync_updates_state_and_relays_to_other_peers_without_echo() {
        let (state, _input_rx, _adb_rx, dir) = test_state();
        state.pairing.set_require_confirmation(false);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_state = Arc::clone(&state);
        tokio::spawn(async move {
            loop {
                if let Ok((stream, peer_addr)) = listener.accept().await {
                    let st = Arc::clone(&server_state);
                    tokio::spawn(async move {
                        let _ = handle_connection(stream, peer_addr, st, None).await;
                    });
                }
            }
        });

        let pin = state.pairing.enable_pairing_mode(120);
        let (mut ws_phone, mut ch_phone, _) =
            pair_test_peer(addr, "phone-th", "Pixel", "phone", &pin).await;
        let pin2 = state.pairing.enable_pairing_mode(120);
        let (mut ws_tv, mut ch_tv, _) = pair_test_peer(addr, "tv-th", "TV", "tv", &pin2).await;

        let mut env = WireEnvelope::new(
            "phone-th",
            EcosystemEvent::ThemeSync {
                seed: 4287737380,
                mode: "dark".to_string(),
                use_dynamic_color: Some(false),
                preset_id: Some("cyber_lime".to_string()),
            },
        );
        env.seq = Some(77);
        send_enc(&mut ws_phone, &mut ch_phone, &env).await;

        let ack = recv_enc(&mut ws_phone, &mut ch_phone).await;
        assert!(matches!(
            ack.event,
            EcosystemEvent::Ack { ack_seq: 77, ref status, .. } if status == "ok"
        ));

        // Sender must NOT receive echoed theme_sync
        let phone_echo =
            tokio::time::timeout(Duration::from_millis(120), ws_phone.next()).await;
        assert!(phone_echo.is_err(), "theme_sync should not echo to sender");

        // Other peer (TV) must receive relayed theme_sync
        let relayed = recv_enc(&mut ws_tv, &mut ch_tv).await;
        match relayed.event {
            EcosystemEvent::ThemeSync {
                seed,
                mode,
                use_dynamic_color,
                preset_id,
            } => {
                assert_eq!(seed, 4287737380);
                assert_eq!(mode, "dark");
                assert_eq!(use_dynamic_color, Some(false));
                assert_eq!(preset_id.as_deref(), Some("cyber_lime"));
            }
            other => panic!("expected relayed ThemeSync, got {:?}", other),
        }

        let stored = state.theme_state().expect("theme_state should be updated");
        assert_eq!(stored.seed, 4287737380);
        assert_eq!(stored.mode, "dark");
        assert_eq!(stored.source_device_id, "phone-th");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn bulk_file_transfer_succeeds_while_media_state_active() {
        let (state, _input_rx, _adb_rx, dir) = test_state();
        state.pairing.set_require_confirmation(false);
        if let Ok(mut guard) = state.current_media.lock() {
            *guard = Some(MediaStateInfo {
                player: "firefox".into(),
                status: "playing".into(),
                title: "Active Video".into(),
                artist: Some("Channel".into()),
                album: None,
                volume: Some(0.8),
                muted: Some(false),
                position_ms: Some(12000),
                duration_ms: Some(180000),
                can_seek: Some(true),
                url: None,
                can_next: true,
                can_prev: true,
            });
        }
        if let Ok(mut guard) = state.tv_media.lock() {
            *guard = Some(TvMediaStateInfo {
                target: "tv".into(),
                player: "YouTube".into(),
                package_name: Some("com.google.android.youtube.tv".into()),
                status: "paused".into(),
                title: "TV Video".into(),
                artist: None,
                album: None,
                volume: Some(0.3),
                volume_index: Some(30),
                volume_max: Some(100),
                muted: false,
                position_ms: Some(1000),
                duration_ms: Some(60000),
                can_seek: true,
                url: None,
                can_next: true,
                can_prev: true,
            });
        }

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_state = Arc::clone(&state);
        tokio::spawn(async move {
            loop {
                if let Ok((stream, peer_addr)) = listener.accept().await {
                    let st = Arc::clone(&server_state);
                    tokio::spawn(async move {
                        let _ = handle_connection(stream, peer_addr, st, None).await;
                    });
                }
            }
        });

        let pin = state.pairing.enable_pairing_mode(120);
        let client_key = SigningKey::generate(&mut OsRng);
        let pub_b64 = BASE64.encode(client_key.verifying_key().to_bytes());
        let (mut ctrl_ws, _) = connect_async(format!("ws://{}/", addr)).await.unwrap();
        let mut ctrl_ch = client_handshake_v11(
            &mut ctrl_ws,
            "phone-media-xfer",
            vec!["input".into(), "files.v2".into(), "media_control".into()],
        )
        .await;
        let pair_req = WireEnvelope::new(
            "phone-media-xfer",
            EcosystemEvent::PairRequest {
                pin,
                device_name: "Pixel".into(),
                device_type: "phone".into(),
                public_key: pub_b64,
                signature: BASE64.encode(client_key.sign(ctrl_ch.channel_binding()).to_bytes()),
            },
        );
        send_enc(&mut ctrl_ws, &mut ctrl_ch, &pair_req).await;
        let pair_resp = recv_enc(&mut ctrl_ws, &mut ctrl_ch).await;
        assert!(matches!(
            pair_resp.event,
            EcosystemEvent::PairResponse { accepted: true, .. }
        ));

        // Control socket negotiated media_control, so it receives the 2 initial MediaState snapshots.
        let m1 = recv_enc(&mut ctrl_ws, &mut ctrl_ch).await;
        let m2 = recv_enc(&mut ctrl_ws, &mut ctrl_ch).await;
        assert!(matches!(m1.event, EcosystemEvent::MediaState { .. }));
        assert!(matches!(m2.event, EcosystemEvent::MediaState { .. }));

        let payload: Vec<u8> = (0..(128 * 1024)).map(|i| (i % 199) as u8).collect();
        let expected_sha = hex::encode(Sha256::digest(&payload));
        let offer = WireEnvelope::new(
            "phone-media-xfer",
            EcosystemEvent::TransferOffer {
                transfer_id: "tx-media-race".into(),
                name: "shot.png".into(),
                size: payload.len() as u64,
                chunk_size: 256 * 1024,
                direction: "upload".into(),
            },
        );
        send_enc(&mut ctrl_ws, &mut ctrl_ch, &offer).await;
        let accept = recv_enc(&mut ctrl_ws, &mut ctrl_ch).await;
        assert!(matches!(
            accept.event,
            EcosystemEvent::TransferAccept { offset: 0, .. }
        ));

        let (mut bulk, _) = connect_async(format!("ws://{}/", addr)).await.unwrap();
        let mut bch =
            client_handshake_v11(&mut bulk, "phone-media-xfer", vec!["files.v2".into()]).await;
        let auth_env = WireEnvelope::new(
            "phone-media-xfer",
            EcosystemEvent::AuthResponse {
                signature: BASE64.encode(client_key.sign(bch.channel_binding()).to_bytes()),
                device_cert: None,
            },
        );
        send_enc(&mut bulk, &mut bch, &auth_env).await;
        let auth_res = recv_enc(&mut bulk, &mut bch).await;
        assert!(matches!(
            auth_res.event,
            EcosystemEvent::AuthResult { authenticated: true, .. }
        ));

        // Simulate concurrent outbound MediaState broadcast while bulk socket is idle before TransferOpen.
        let media_push = WireEnvelope::new(
            state.device_id.clone(),
            EcosystemEvent::MediaState {
                player: "firefox".into(),
                status: "playing".into(),
                title: "Concurrent Broadcast".into(),
                artist: None,
                album: None,
                volume: Some(0.8),
                can_next: Some(true),
                can_prev: Some(true),
                target: Some("pc".into()),
                package_name: None,
                position_ms: None,
                duration_ms: None,
                can_seek: None,
                url: None,
                muted: Some(false),
            },
        );
        let _ = state
            .outbound_tx
            .send(serde_json::to_string(&media_push).unwrap());
        tokio::time::sleep(Duration::from_millis(30)).await;

        // Immediately open upload on bulk socket: must receive TransferAccept, NOT MediaState
        let open_env = WireEnvelope::new(
            "phone-media-xfer",
            EcosystemEvent::TransferOpen {
                transfer_id: "tx-media-race".into(),
                direction: "upload".into(),
                offset: 0,
            },
        );
        send_enc(&mut bulk, &mut bch, &open_env).await;
        let open_reply = recv_enc(&mut bulk, &mut bch).await;
        assert!(
            matches!(
                open_reply.event,
                EcosystemEvent::TransferAccept { offset: 0, .. }
            ),
            "bulk socket should receive TransferAccept directly, got {:?}",
            open_reply.event
        );

        let (c, ct) = bch.seal_bytes(&payload).unwrap();
        let mut bin = Vec::with_capacity(4 + ct.len());
        bin.extend_from_slice(&(c as u32).to_be_bytes());
        bin.extend_from_slice(&ct);
        bulk.send(Message::Binary(bin)).await.unwrap();

        let done_env = WireEnvelope::new(
            "phone-media-xfer",
            EcosystemEvent::TransferDone {
                transfer_id: "tx-media-race".into(),
                total_bytes: payload.len() as u64,
                sha256: expected_sha.clone(),
            },
        );
        send_enc(&mut bulk, &mut bch, &done_env).await;
        let done_reply = recv_enc(&mut bulk, &mut bch).await;
        assert!(matches!(
            done_reply.event,
            EcosystemEvent::TransferDone { ref sha256, .. } if sha256 == &expected_sha
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn clipboard_sync_relays_between_peers_without_echo() {
        let (state, _input_rx, _adb_rx, dir) = test_state();
        state.pairing.set_require_confirmation(false);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_state = Arc::clone(&state);
        tokio::spawn(async move {
            loop {
                if let Ok((stream, peer_addr)) = listener.accept().await {
                    let st = Arc::clone(&server_state);
                    tokio::spawn(async move {
                        let _ = handle_connection(stream, peer_addr, st, None).await;
                    });
                }
            }
        });

        let pin = state.pairing.enable_pairing_mode(120);
        let (mut ws_phone, mut ch_phone, _) =
            pair_test_peer(addr, "phone-clip", "Pixel", "phone", &pin).await;
        let pin2 = state.pairing.enable_pairing_mode(120);
        let (mut ws_tv, mut ch_tv, _) = pair_test_peer(addr, "tv-clip", "TV", "tv", &pin2).await;

        let mut env = WireEnvelope::new(
            "phone-clip",
            EcosystemEvent::ClipboardSync {
                mime_type: "text/plain".to_string(),
                payload: "three-way mesh text".to_string(),
                content_hash: None,
            },
        );
        env.seq = Some(88);
        send_enc(&mut ws_phone, &mut ch_phone, &env).await;

        let ack = recv_enc(&mut ws_phone, &mut ch_phone).await;
        assert!(matches!(
            ack.event,
            EcosystemEvent::Ack { ack_seq: 88, ref status, .. } if status == "ok"
        ));

        let phone_echo =
            tokio::time::timeout(Duration::from_millis(120), ws_phone.next()).await;
        assert!(phone_echo.is_err(), "clipboard_sync should not echo to sender");

        let relayed = recv_enc(&mut ws_tv, &mut ch_tv).await;
        match relayed.event {
            EcosystemEvent::ClipboardSync { payload, .. } => {
                assert_eq!(payload, "three-way mesh text");
            }
            other => panic!("expected relayed ClipboardSync, got {:?}", other),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn incoming_transfer_offer_waits_for_consent_and_accepts_or_rejects() {
        let (state, _input_rx, _adb_rx, dir) = test_state();
        state.pairing.set_require_confirmation(false);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_state = Arc::clone(&state);
        tokio::spawn(async move {
            loop {
                if let Ok((stream, peer_addr)) = listener.accept().await {
                    let st = Arc::clone(&server_state);
                    tokio::spawn(async move {
                        let _ = handle_connection(stream, peer_addr, st, None).await;
                    });
                }
            }
        });

        let pin = state.pairing.enable_pairing_mode(120);
        let client_key = SigningKey::generate(&mut OsRng);
        let pub_b64 = BASE64.encode(client_key.verifying_key().to_bytes());
        let (mut ws, _) = connect_async(format!("ws://{}/", addr)).await.unwrap();
        let mut ch = client_handshake_v11(
            &mut ws,
            "phone-consent",
            vec!["input".into(), "files.v2".into()],
        )
        .await;
        let pair_req = WireEnvelope::new(
            "phone-consent",
            EcosystemEvent::PairRequest {
                pin,
                device_name: "Pixel Consent".into(),
                device_type: "phone".into(),
                public_key: pub_b64,
                signature: BASE64.encode(client_key.sign(ch.channel_binding()).to_bytes()),
            },
        );
        send_enc(&mut ws, &mut ch, &pair_req).await;
        let pair_resp = recv_enc(&mut ws, &mut ch).await;
        assert!(matches!(
            pair_resp.event,
            EcosystemEvent::PairResponse { accepted: true, .. }
        ));
        assert_eq!(
            state.pairing.peer_display_name("phone-consent"),
            "Pixel Consent"
        );

        // Enable confirmation so FileConsentMode::Ask waits for user Accept/Reject
        state.pairing.set_require_confirmation(true);

        // 1) Accepted transfer offer
        let offer_accept = WireEnvelope::new(
            "phone-consent",
            EcosystemEvent::TransferOffer {
                transfer_id: "tx-consent-accept".into(),
                name: "photo.jpg".into(),
                size: 1024,
                chunk_size: 256 * 1024,
                direction: "upload".into(),
            },
        );
        send_enc(&mut ws, &mut ch, &offer_accept).await;

        let mut found = false;
        for _ in 0..40 {
            if state
                .transfers
                .list_pending_prompts()
                .iter()
                .any(|p| p.transfer_id == "tx-consent-accept")
            {
                found = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        assert!(found, "pending consent prompt should appear");
        assert!(state.transfers.resolve_consent("tx-consent-accept", true));

        let accept_reply = recv_enc(&mut ws, &mut ch).await;
        assert!(matches!(
            accept_reply.event,
            EcosystemEvent::TransferAccept { ref transfer_id, offset: 0 }
                if transfer_id == "tx-consent-accept"
        ));

        // 2) Rejected transfer offer
        let offer_reject = WireEnvelope::new(
            "phone-consent",
            EcosystemEvent::TransferOffer {
                transfer_id: "tx-consent-reject".into(),
                name: "secret.zip".into(),
                size: 2048,
                chunk_size: 256 * 1024,
                direction: "upload".into(),
            },
        );
        send_enc(&mut ws, &mut ch, &offer_reject).await;

        let mut found_rej = false;
        for _ in 0..40 {
            if state
                .transfers
                .list_pending_prompts()
                .iter()
                .any(|p| p.transfer_id == "tx-consent-reject")
            {
                found_rej = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        assert!(found_rej, "second pending consent prompt should appear");
        assert!(state.transfers.resolve_consent("tx-consent-reject", false));

        let reject_reply = recv_enc(&mut ws, &mut ch).await;
        assert!(matches!(
            reject_reply.event,
            EcosystemEvent::TransferReject { ref transfer_id, .. }
                if transfer_id == "tx-consent-reject"
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn routes_mouse_events_by_target_and_tv_adb_availability() {
        let (state, mut input_rx, mut adb_rx, dir) = test_state();
        let mut outbound_rx = state.outbound_tx.subscribe();
        let (mut auth, _, _) = ConnectionAuth::new("127.0.0.1".to_string(), None);

        // 1. target = "tv" with ADB connected -> goes to adb_tx only
        route_mouse_with_adb(
            &state,
            &mut auth,
            Some("tv"),
            "{\"type\":\"mouse_move\",\"dx\":10,\"dy\":5,\"target\":\"tv\"}",
            true,
            InputCommand::MouseMove { dx: 10.0, dy: 5.0 },
            DeviceCommand::MouseMove {
                target: DeviceTarget::Tv,
                dx: 10.0,
                dy: 5.0,
            },
        );
        assert!(matches!(
            adb_rx.try_recv(),
            Ok(DeviceCommand::MouseMove { target: DeviceTarget::Tv, .. })
        ));
        assert!(input_rx.try_recv().is_err());
        assert_eq!(auth.skip_mouse_inputs, 0);

        // 2. target = "tv" without ADB -> broadcasts over outbound_tx & increments skip_mouse_inputs
        let raw_tv = "{\"type\":\"mouse_click\",\"button\":\"right\",\"state\":\"click\",\"target\":\"tv\"}";
        route_mouse_with_adb(
            &state,
            &mut auth,
            Some("tv"),
            raw_tv,
            false,
            InputCommand::MouseClick {
                button: "right".to_string(),
                state: "click".to_string(),
            },
            DeviceCommand::MouseClick {
                target: DeviceTarget::Tv,
                button: "right".to_string(),
                state: "click".to_string(),
            },
        );
        assert_eq!(outbound_rx.try_recv().unwrap(), raw_tv);
        assert!(input_rx.try_recv().is_err());
        assert_eq!(auth.skip_mouse_inputs, 1);

        // 3. target = None / "pc" -> goes to PC input_tx
        route_mouse_with_adb(
            &state,
            &mut auth,
            None,
            "{\"type\":\"mouse_scroll\",\"dx\":0,\"dy\":-2}",
            true,
            InputCommand::MouseScroll { dx: 0.0, dy: -2.0 },
            DeviceCommand::MouseScroll {
                target: DeviceTarget::Tv,
                dx: 0.0,
                dy: -2.0,
            },
        );
        assert!(matches!(
            input_rx.try_recv(),
            Ok(InputCommand::MouseScroll { .. })
        ));
        assert!(adb_rx.try_recv().is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn incoming_phone_media_state_caches_into_phone_media() {
        let (state, _input_rx, _adb_rx, dir) = test_state();
        state.pairing.set_require_confirmation(false);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_state = Arc::clone(&state);
        tokio::spawn(async move {
            loop {
                if let Ok((stream, peer_addr)) = listener.accept().await {
                    let st = Arc::clone(&server_state);
                    tokio::spawn(async move {
                        let _ = handle_connection(stream, peer_addr, st, None).await;
                    });
                }
            }
        });

        let pin = state.pairing.enable_pairing_mode(120);
        let client_key = SigningKey::generate(&mut OsRng);
        let pub_b64 = BASE64.encode(client_key.verifying_key().to_bytes());
        let (mut ws, _) = connect_async(format!("ws://{}/", addr)).await.unwrap();
        let mut ch = client_handshake_v11(
            &mut ws,
            "phone-media",
            vec!["media_control".into()],
        )
        .await;
        let pair_req = WireEnvelope::new(
            "phone-media",
            EcosystemEvent::PairRequest {
                pin,
                device_name: "Pixel Media".into(),
                device_type: "phone".into(),
                public_key: pub_b64,
                signature: BASE64.encode(client_key.sign(ch.channel_binding()).to_bytes()),
            },
        );
        send_enc(&mut ws, &mut ch, &pair_req).await;
        let pair_resp = recv_enc(&mut ws, &mut ch).await;
        assert!(matches!(
            pair_resp.event,
            EcosystemEvent::PairResponse { accepted: true, .. }
        ));

        let mut env = WireEnvelope::new(
            "phone-media",
            EcosystemEvent::MediaState {
                player: "Spotify".into(),
                status: "playing".into(),
                title: "Test Song".into(),
                artist: Some("Artist".into()),
                album: None,
                volume: Some(0.5),
                can_next: Some(true),
                can_prev: Some(true),
                target: Some("phone".into()),
                package_name: None,
                position_ms: Some(12000),
                duration_ms: Some(240000),
                can_seek: Some(true),
                url: None,
                muted: Some(false),
            },
        );
        env.seq = Some(42);
        send_enc(&mut ws, &mut ch, &env).await;
        let ack = recv_enc(&mut ws, &mut ch).await;
        assert!(matches!(
            ack.event,
            EcosystemEvent::Ack { ack_seq: 42, ref status, .. } if status == "ok"
        ));

        let cached = state.phone_media().expect("phone_media cached");
        assert_eq!(cached.target, "phone");
        assert_eq!(cached.player, "Spotify");
        assert_eq!(cached.title, "Test Song");
        assert_eq!(cached.artist.as_deref(), Some("Artist"));
        assert_eq!(cached.status, "playing");
        assert_eq!(cached.position_ms, Some(12000));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn notification_mirror_dedupes_and_bounds_seen_cache() {
        let cache = Mutex::new(VecDeque::with_capacity(MAX_SEEN_NOTIFICATIONS));
        assert!(record_seen_notification(&cache, "phone|k1|100|abc"));
        // Exact duplicate suppressed
        assert!(!record_seen_notification(&cache, "phone|k1|100|abc"));
        // Distinct key accepted
        assert!(record_seen_notification(&cache, "phone|k2|101|def"));

        for i in 0..260 {
            let key = format!("phone|k{}|{}|h{}", i, 200 + i, i);
            let _ = record_seen_notification(&cache, &key);
        }
        let guard = cache.lock().unwrap();
        assert_eq!(guard.len(), MAX_SEEN_NOTIFICATIONS);
        assert!(guard.iter().any(|k| k == "phone|k259|459|h259"));
        assert!(!guard.iter().any(|k| k == "phone|k1|100|abc"));
    }
}
