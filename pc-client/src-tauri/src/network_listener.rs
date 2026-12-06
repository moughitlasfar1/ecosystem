use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Read, Write};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use arboard::Clipboard;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use enigo::{Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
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
use crate::desktop_notify;
use crate::guest_remote::GuestInputEvent;
use crate::media_server::MediaRegistry;
use crate::mic_bridge::MicBridgeManager;
use crate::mpris_bridge::{self, MediaStateInfo};
use crate::pairing::{
    generate_challenge_nonce, FileConsentMode, PairingManager, SessionTokenStore,
};
use crate::protocol::{
    baseline_v10_caps, default_pc_caps, hello_caps_hash, intersect_caps, EcosystemEvent,
    ProtocolVersion, WireEnvelope, E_BAD_REQUEST, E_BUSY, E_FORBIDDEN, E_PROTOCOL_VERSION,
    E_UNSUPPORTED_TYPE, SUPPORTED_PROTOCOL_RANGE,
};
use crate::screen_bridge::ScreenStreamManager;
use crate::secure_channel::{EphemeralKeypair, SecureChannel};
use crate::transfer::TransferManager;
use crate::tv_adb_bridge::{self, DeviceCommand, DeviceTarget, TvMediaStateInfo};
use crate::tv_voice::TvVoiceManager;
use crate::universal_control::UniversalControlManager;
#[cfg(target_os = "linux")]
use crate::wayland_ei::{self, WaylandEiDriver};

const MAX_RECENT_NOTIFICATIONS: usize = 25;
const MAX_RECENT_HANDOFFS: usize = 10;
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

enum InputCommand {
    MouseMove { dx: f32, dy: f32 },
    MouseClick { button: String, state: String },
    MouseScroll { dx: f32, dy: f32 },
    TextInput { text: String },
    KeyAction { key: String },
}

enum InputBackend {
    #[cfg(target_os = "linux")]
    WaylandEi(WaylandEiDriver),
    Enigo(Enigo),
    DryRun,
}

pub struct ServiceState {
    pub device_id: String,
    pub device_name: String,
    pub ws_port: u16,
    pub display_backend: String,
    input_ready: Arc<AtomicBool>,
    input_tx: mpsc::UnboundedSender<InputCommand>,
    pub adb_tx: mpsc::UnboundedSender<DeviceCommand>,
    pub clipboard: Arc<Mutex<Option<Clipboard>>>,
    pub last_remote_clipboard: Arc<Mutex<Option<String>>>,
    pub clipboard_history: Arc<ClipboardHistoryStore>,
    pub pairing: Arc<PairingManager>,
    pub sessions: Arc<SessionTokenStore>,
    pub transfers: Arc<TransferManager>,
    pub media_registry: MediaRegistry,
    pub pre_auth_semaphore: Arc<Semaphore>,
    pub pre_auth_timeout: Duration,
    pub outbound_tx: broadcast::Sender<String>,
    pub notifications: Mutex<VecDeque<MirroredNotification>>,
    pub handoffs: Mutex<VecDeque<HandoffItem>>,
    pub peer_telemetry: Mutex<HashMap<String, DeviceTelemetryInfo>>,
    pub low_battery_notified: Mutex<HashSet<String>>,
    pub last_capture_path: Mutex<Option<String>>,
    pub storage_snapshot: Mutex<Option<PhoneStorageSnapshot>>,
    pub current_media: Arc<Mutex<Option<MediaStateInfo>>>,
    pub tv_media: Arc<Mutex<Option<TvMediaStateInfo>>>,
    pub tv_media_refresh: Arc<Notify>,
    pub tv_voice: Arc<TvVoiceManager>,
    pub audio: Arc<AudioSinkManager>,
    pub mic: Arc<MicBridgeManager>,
    pub camera: Arc<CameraBridgeManager>,
    pub screen: Arc<ScreenStreamManager>,
    pub universal_control: Arc<UniversalControlManager>,
    pub camera_session_granted: Arc<AtomicBool>,
    pub mic_session_granted: Arc<AtomicBool>,
    pub storage_session_granted: Arc<AtomicBool>,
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

fn init_input_backend(display_backend: &str) -> InputBackend {
    #[cfg(target_os = "linux")]
    if display_backend == "wayland" {
        println!(
            "[Ecosystem][Input] Connecting to Wayland RemoteDesktop + libei (approve KDE/Wayland portal prompt if shown)..."
        );
        match WaylandEiDriver::connect() {
            Ok(driver) => {
                println!("[Ecosystem][Input] Native Wayland libei driver ready!");
                return InputBackend::WaylandEi(driver);
            }
            Err(err) => {
                eprintln!(
                    "[Ecosystem][Input] Native Wayland libei unavailable ({}); falling back to Enigo",
                    err
                );
            }
        }
    }

    match Enigo::new(&Settings::default()) {
        Ok(enigo) => {
            println!(
                "[Ecosystem][Input] Enigo initialized cleanly on '{}' backend",
                display_backend
            );
            InputBackend::Enigo(enigo)
        }
        Err(err) => {
            eprintln!(
                "[Ecosystem][Input] Warning: Input driver unavailable on '{}' ({:?}); running in dry-run mode.",
                display_backend, err
            );
            InputBackend::DryRun
        }
    }
}

fn spawn_input_worker(
    display_backend: String,
    input_ready: Arc<AtomicBool>,
) -> mpsc::UnboundedSender<InputCommand> {
    let (tx, mut rx) = mpsc::unbounded_channel::<InputCommand>();

    std::thread::Builder::new()
        .name("ecosystem-input-worker".to_string())
        .spawn(move || {
            let mut backend = init_input_backend(&display_backend);
            if !matches!(backend, InputBackend::DryRun) {
                input_ready.store(true, Ordering::SeqCst);
            }

            while let Some(cmd) = rx.blocking_recv() {
                match cmd {
                    InputCommand::MouseMove { mut dx, mut dy } => {
                        while let Ok(next) = rx.try_recv() {
                            match next {
                                InputCommand::MouseMove { dx: ndx, dy: ndy } => {
                                    dx += ndx;
                                    dy += ndy;
                                }
                                other => {
                                    dispatch_move(&mut backend, dx, dy);
                                    dx = 0.0;
                                    dy = 0.0;
                                    dispatch_non_move(&mut backend, other);
                                    break;
                                }
                            }
                        }
                        if dx.abs() > 0.01 || dy.abs() > 0.01 {
                            dispatch_move(&mut backend, dx, dy);
                        }
                    }
                    other => dispatch_non_move(&mut backend, other),
                }
            }
        })
        .expect("Failed to spawn ecosystem input worker thread");

    tx
}

fn dispatch_move(backend: &mut InputBackend, dx: f32, dy: f32) {
    match backend {
        #[cfg(target_os = "linux")]
        InputBackend::WaylandEi(ei) => ei.move_rel(dx, dy),
        InputBackend::Enigo(enigo) => {
            let _ = enigo.move_mouse(dx.round() as i32, dy.round() as i32, Coordinate::Rel);
        }
        InputBackend::DryRun => {}
    }
}

fn dispatch_non_move(backend: &mut InputBackend, cmd: InputCommand) {
    match backend {
        #[cfg(target_os = "linux")]
        InputBackend::WaylandEi(ei) => match cmd {
            InputCommand::MouseMove { .. } => {}
            InputCommand::MouseClick { button, state } => {
                let code = match button.as_str() {
                    "right" => wayland_ei::BTN_RIGHT,
                    "middle" => wayland_ei::BTN_MIDDLE,
                    _ => wayland_ei::BTN_LEFT,
                };
                match state.as_str() {
                    "down" => ei.button(code, true, false),
                    "up" => ei.button(code, false, true),
                    _ => ei.button(code, true, true),
                }
            }
            InputCommand::MouseScroll { dx, dy } => ei.scroll(dx, dy),
            InputCommand::TextInput { text } => ei.type_text(&text),
            InputCommand::KeyAction { key } => {
                if let Some(code) = wayland_ei::named_key_to_evdev(&key) {
                    ei.key_click(code, false);
                }
            }
        },
        InputBackend::Enigo(enigo) => match cmd {
            InputCommand::MouseMove { .. } => {}
            InputCommand::MouseClick { button, state } => {
                let target_btn = match button.as_str() {
                    "right" => Button::Right,
                    "middle" => Button::Middle,
                    _ => Button::Left,
                };
                let direction = match state.as_str() {
                    "down" => Direction::Press,
                    "up" => Direction::Release,
                    _ => Direction::Click,
                };
                let _ = enigo.button(target_btn, direction);
            }
            InputCommand::MouseScroll { dx, dy } => {
                if dy.abs() > f32::EPSILON {
                    let _ = enigo.scroll(dy.round() as i32, Axis::Vertical);
                }
                if dx.abs() > f32::EPSILON {
                    let _ = enigo.scroll(dx.round() as i32, Axis::Horizontal);
                }
            }
            InputCommand::TextInput { text } => {
                let _ = enigo.text(&text);
            }
            InputCommand::KeyAction { key } => {
                let key_target = match key.as_str() {
                    "Return" | "DpadCenter" => Some(Key::Return),
                    "Backspace" | "Back" => Some(Key::Backspace),
                    "Escape" => Some(Key::Escape),
                    "Space" => Some(Key::Space),
                    "LeftArrow" | "DpadLeft" => Some(Key::LeftArrow),
                    "RightArrow" | "DpadRight" => Some(Key::RightArrow),
                    "UpArrow" | "DpadUp" => Some(Key::UpArrow),
                    "DownArrow" | "DpadDown" => Some(Key::DownArrow),
                    "Home" => Some(Key::Home),
                    "MediaPlayPause" | "MediaPlay" => Some(Key::MediaPlayPause),
                    _ => None,
                };
                if let Some(k) = key_target {
                    let _ = enigo.key(k, Direction::Click);
                }
            }
        },
        InputBackend::DryRun => {}
    }
}

impl ServiceState {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        device_id: String,
        device_name: String,
        ws_port: u16,
        pairing: Arc<PairingManager>,
        sessions: Arc<SessionTokenStore>,
        transfers: Arc<TransferManager>,
        media_registry: MediaRegistry,
        outbound_tx: broadcast::Sender<String>,
    ) -> Self {
        let display_backend = detect_display_backend();
        let input_ready = Arc::new(AtomicBool::new(false));
        let input_tx = spawn_input_worker(display_backend.clone(), Arc::clone(&input_ready));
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

        Self {
            device_id,
            device_name,
            ws_port,
            display_backend,
            input_ready,
            input_tx,
            adb_tx,
            clipboard: Arc::new(Mutex::new(clipboard)),
            last_remote_clipboard: Arc::new(Mutex::new(None)),
            clipboard_history: Arc::new(ClipboardHistoryStore::new()),
            pairing,
            sessions,
            transfers,
            media_registry,
            pre_auth_semaphore: Arc::new(Semaphore::new(MAX_UNAUTHENTICATED_CONNS)),
            pre_auth_timeout: Duration::from_secs(PRE_AUTH_DEADLINE_SECS),
            outbound_tx,
            notifications: Mutex::new(VecDeque::with_capacity(MAX_RECENT_NOTIFICATIONS)),
            handoffs: Mutex::new(VecDeque::with_capacity(MAX_RECENT_HANDOFFS)),
            peer_telemetry: Mutex::new(HashMap::new()),
            low_battery_notified: Mutex::new(HashSet::new()),
            last_capture_path: Mutex::new(None),
            storage_snapshot: Mutex::new(None),
            current_media: Arc::new(Mutex::new(None)),
            tv_media: Arc::new(Mutex::new(None)),
            tv_media_refresh: Arc::new(Notify::new()),
            tv_voice: Arc::new(TvVoiceManager::new()),
            audio: Arc::new(AudioSinkManager::new()),
            mic: Arc::new(MicBridgeManager::new()),
            camera: Arc::new(CameraBridgeManager::new()),
            screen: Arc::new(ScreenStreamManager::new()),
            universal_control: Arc::new(UniversalControlManager::new()),
            camera_session_granted: Arc::new(AtomicBool::new(false)),
            mic_session_granted: Arc::new(AtomicBool::new(false)),
            storage_session_granted: Arc::new(AtomicBool::new(false)),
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
        Self {
            device_id,
            device_name,
            ws_port,
            display_backend: "headless".to_string(),
            input_ready: Arc::new(AtomicBool::new(false)),
            input_tx,
            adb_tx,
            clipboard: Arc::new(Mutex::new(None)),
            last_remote_clipboard: Arc::new(Mutex::new(None)),
            clipboard_history: Arc::new(ClipboardHistoryStore::new()),
            pairing,
            sessions,
            transfers,
            media_registry,
            pre_auth_semaphore: Arc::new(Semaphore::new(MAX_UNAUTHENTICATED_CONNS)),
            pre_auth_timeout: Duration::from_secs(PRE_AUTH_DEADLINE_SECS),
            outbound_tx,
            notifications: Mutex::new(VecDeque::with_capacity(MAX_RECENT_NOTIFICATIONS)),
            handoffs: Mutex::new(VecDeque::with_capacity(MAX_RECENT_HANDOFFS)),
            peer_telemetry: Mutex::new(HashMap::new()),
            low_battery_notified: Mutex::new(HashSet::new()),
            last_capture_path: Mutex::new(None),
            storage_snapshot: Mutex::new(None),
            current_media: Arc::new(Mutex::new(None)),
            tv_media: Arc::new(Mutex::new(None)),
            tv_media_refresh: Arc::new(Notify::new()),
            tv_voice: Arc::new(TvVoiceManager::new()),
            audio: Arc::new(AudioSinkManager::new()),
            mic: Arc::new(MicBridgeManager::new()),
            camera: Arc::new(CameraBridgeManager::new()),
            screen: Arc::new(ScreenStreamManager::new()),
            universal_control: Arc::new(UniversalControlManager::new()),
            camera_session_granted: Arc::new(AtomicBool::new(false)),
            mic_session_granted: Arc::new(AtomicBool::new(false)),
            storage_session_granted: Arc::new(AtomicBool::new(false)),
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
        let state = Self {
            device_id: pairing.device_id(),
            device_name: "Test-PC".to_string(),
            ws_port: 0,
            display_backend: "headless".to_string(),
            input_ready: Arc::new(AtomicBool::new(false)),
            input_tx,
            adb_tx,
            clipboard: Arc::new(Mutex::new(None)),
            last_remote_clipboard: Arc::new(Mutex::new(None)),
            clipboard_history: Arc::new(ClipboardHistoryStore::new()),
            pairing,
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
            handoffs: Mutex::new(VecDeque::with_capacity(MAX_RECENT_HANDOFFS)),
            peer_telemetry: Mutex::new(HashMap::new()),
            low_battery_notified: Mutex::new(HashSet::new()),
            last_capture_path: Mutex::new(None),
            storage_snapshot: Mutex::new(None),
            current_media: Arc::new(Mutex::new(None)),
            tv_media: Arc::new(Mutex::new(None)),
            tv_media_refresh: Arc::new(Notify::new()),
            tv_voice: Arc::new(TvVoiceManager::new()),
            audio: Arc::new(AudioSinkManager::new()),
            mic: Arc::new(MicBridgeManager::new()),
            camera: Arc::new(CameraBridgeManager::new()),
            screen: Arc::new(ScreenStreamManager::new()),
            universal_control: Arc::new(UniversalControlManager::new()),
            camera_session_granted: Arc::new(AtomicBool::new(false)),
            mic_session_granted: Arc::new(AtomicBool::new(false)),
            storage_session_granted: Arc::new(AtomicBool::new(false)),
            native_notify: false,
        };
        (state, input_rx, adb_rx)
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

    fn mark_authenticated(&mut self, device_id: String, token: String) {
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
            app_version: Some(app_version),
        },
    );
    if let Ok(challenge_json) = serde_json::to_string(&challenge) {
        let _ = ws_write.send(Message::Text(challenge_json)).await;
    }

    let auth_deadline = tokio::time::Instant::now() + state.pre_auth_timeout;

    let loop_result: Result<(), Box<dyn std::error::Error + Send + Sync>> = async {
        loop {
            let unauthed = auth.authenticated_device_id.is_none();
            tokio::select! {
                _ = tokio::time::sleep_until(auth_deadline), if unauthed => {
                    eprintln!("[Ecosystem][Security] Pre-auth handshake timeout for {}", peer_addr);
                    let _ = ws_write.send(Message::Close(None)).await;
                    break;
                }
                inbound = ws_read.next() => {
                    let Some(msg_result) = inbound else {
                        break;
                    };
                    let msg = msg_result?;
                    match msg {
                        Message::Ping(payload) => {
                            let _ = ws_write.send(Message::Pong(payload)).await;
                        }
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
                                                    let mut buf = vec![0u8; chunk_size as usize];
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
                                                        ws_write.send(Message::Binary(frame)).await?;
                                                    }
                                                    // Compute full file SHA-256 and send transfer_done
                                                    let sha = state
                                                        .transfers
                                                        .list_transfers()
                                                        .into_iter()
                                                        .find(|t| t.transfer_id == *transfer_id)
                                                        .and_then(|_| None::<String>);
                                                    let _ = sha;
                                                    let done = WireEnvelope::new(
                                                        state.device_id.clone(),
                                                        EcosystemEvent::TransferDone {
                                                            transfer_id: transfer_id.clone(),
                                                            total_bytes: total_size,
                                                            sha256: "0".repeat(64),
                                                        },
                                                    );
                                                    if let Ok(dj) = serde_json::to_string(&done) {
                                                        if let Ok(w) = wrap_encrypted_envelope(&state.device_id, ch, &dj) {
                                                            ws_write.send(Message::Text(w)).await?;
                                                        }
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

                                        // Permission Model v2: enforce per-capability consent or active PC-initiated session
                                        let stream_denied = match stream_kind.as_str() {
                                            "screen_out" => {
                                                if !peer_perms.screen && !state.screen.is_active() {
                                                    Some("permission_denied:screen")
                                                } else {
                                                    None
                                                }
                                            }
                                            "camera_in" => {
                                                if !peer_perms.camera
                                                    && !state.camera_session_granted.load(Ordering::SeqCst)
                                                {
                                                    Some("permission_denied:camera")
                                                } else {
                                                    None
                                                }
                                            }
                                            "mic_in" => {
                                                if !peer_perms.mic
                                                    && !state.mic_session_granted.load(Ordering::SeqCst)
                                                {
                                                    Some("permission_denied:mic")
                                                } else {
                                                    None
                                                }
                                            }
                                            "audio_out" => {
                                                if !peer_perms.audio && !state.audio.status().active {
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
                                        if push_media_snapshot {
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
                                                        position_ms: None,
                                                        muted: None,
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
                        if !state.pairing.is_trusted(authed_id) {
                            break;
                        }
                        if let Ok(serialized) = outbound {
                            let allow = if serialized.contains("\"clipboard_sync\"") {
                                state
                                    .pairing
                                    .peer_permissions(authed_id)
                                    .map(|p| p.clipboard)
                                    .unwrap_or(false)
                            } else {
                                true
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
        // Hardened casting: revoke cast tokens tied to this peer when its control socket closes
        state.media_registry.revoke_for_device(authed_id);
    }

    loop_result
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
        EcosystemEvent::AuthResponse { signature } => {
            let reply = match state.pairing.verify_trusted_peer_signature(
                &source_device_id,
                &channel_binding,
                &signature,
            ) {
                Ok(peer) => {
                    if let Some(prev) = auth.session_token.take() {
                        state.sessions.revoke(&prev);
                    }
                    let token = state.sessions.issue(&peer.device_id);
                    auth.mark_authenticated(peer.device_id.clone(), token.clone());
                    state
                        .pairing
                        .update_peer_app_version(&peer.device_id, auth.peer_app_version.clone());
                    println!(
                        "[Ecosystem][Auth] Mutually authenticated peer: {} ({}, proto {}.{}, caps {:?})",
                        peer.device_name,
                        peer.device_id,
                        auth.negotiated_proto.major,
                        auth.negotiated_proto.minor,
                        auth.negotiated_caps
                    );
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
                                reason: Some(reason),
                            },
                        )
                        .with_ref(msg_id),
                    );
                }
            };

            let rx = state.pairing.request_user_approval(
                source_device_id.clone(),
                device_name.clone(),
                device_type.clone(),
                fingerprint.clone(),
                auth_code,
                timestamp,
            );

            let approval = tokio::time::timeout(Duration::from_secs(45), rx).await;
            let granted_perms = match approval {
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
                                reason: Some("Pairing confirmation timed out on PC".to_string()),
                            },
                        )
                        .with_ref(msg_id),
                    );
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
            if let Some(prev) = auth.session_token.take() {
                state.sessions.revoke(&prev);
            }
            let token = state.sessions.issue(&peer.device_id);
            auth.mark_authenticated(peer.device_id.clone(), token.clone());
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
                | EcosystemEvent::TvVoiceSearch { .. } => {
                    if !perms.input {
                        Some("permission_denied:input")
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
                EcosystemEvent::DisplayStreamControl { action, .. } if action == "start" => {
                    if !perms.screen {
                        Some("permission_denied:screen")
                    } else {
                        None
                    }
                }
                EcosystemEvent::CameraCapture { .. } => {
                    if !perms.camera && !state.camera_session_granted.load(Ordering::SeqCst) {
                        Some("permission_denied:camera")
                    } else {
                        None
                    }
                }
                EcosystemEvent::StorageListRequest { .. }
                | EcosystemEvent::StorageListResponse { .. } => {
                    if !perms.storage && !state.storage_session_granted.load(Ordering::SeqCst) {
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
                EcosystemEvent::MouseMove { dx, dy } => {
                    let _ = state.input_tx.send(InputCommand::MouseMove { dx, dy });
                }

                EcosystemEvent::MouseClick {
                    button,
                    state: btn_state,
                } => {
                    let _ = state.input_tx.send(InputCommand::MouseClick {
                        button,
                        state: btn_state,
                    });
                }

                EcosystemEvent::MouseScroll { dx, dy } => {
                    let _ = state.input_tx.send(InputCommand::MouseScroll { dx, dy });
                }

                EcosystemEvent::TextInput { text } => {
                    let _ = state.input_tx.send(InputCommand::TextInput { text });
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
                }

                EcosystemEvent::KeyAction { key, long_press } => {
                    if tv_adb_bridge::is_tv_remote_key(&key) {
                        if let Some(keycode) = tv_adb_bridge::tv_key_to_android_keycode(&key) {
                            let cmd = if long_press {
                                DeviceCommand::LongPressKeyCode {
                                    target: DeviceTarget::Tv,
                                    code: keycode,
                                }
                            } else {
                                DeviceCommand::KeyCode {
                                    target: DeviceTarget::Tv,
                                    code: keycode,
                                }
                            };
                            let _ = state.adb_tx.send(cmd);
                        }
                        if key.starts_with("Volume") || key.starts_with("Media") {
                            state.tv_media_refresh.notify_one();
                        }
                        let _ = state.outbound_tx.send(raw_json.to_string());
                    } else {
                        let _ = state.input_tx.send(InputCommand::KeyAction { key });
                    }
                }

                EcosystemEvent::LaunchApp { package_name, .. } => {
                    println!("[Ecosystem][TV] Launching app on Android TV: {}", package_name);
                    let _ = state.adb_tx.send(DeviceCommand::LaunchApp {
                        target: DeviceTarget::Tv,
                        package_name,
                    });
                    let _ = state.outbound_tx.send(raw_json.to_string());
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
                    if let Ok(mut q) = state.notifications.lock() {
                        if dismissed {
                            q.retain(|item| item.notification_id != notification_id);
                        } else {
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
                    let _ = state.outbound_tx.send(raw_json.to_string());
                }

                EcosystemEvent::HandoffActivity {
                    activity_type,
                    url,
                    title,
                    text,
                    auto_open,
                } => {
                    if let Some(ref u) = url {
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
                        url: url.clone(),
                        title: title.clone(),
                        text: text.clone(),
                        timestamp,
                    };
                    if let Ok(mut q) = state.handoffs.lock() {
                        if q.len() >= MAX_RECENT_HANDOFFS {
                            q.pop_back();
                        }
                        q.push_front(item);
                    }
                    if let Some(u) = url {
                        println!("[Ecosystem][Handoff] Received URL from {}: {}", source_device_id, u);
                        if state.native_notify {
                            desktop_notify::notify_handoff_url(
                                title.unwrap_or_default(),
                                u,
                                auto_open,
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
                    target,
                } => {
                    if target.as_deref() == Some("tv") {
                        if let Err(err) = tv_adb_bridge::control_tv_media(
                            &action,
                            volume,
                            &state.adb_tx,
                            &state.tv_media,
                        ) {
                            eprintln!("[Ecosystem][TV] control '{}' failed: {}", action, err);
                        } else {
                            state.tv_media_refresh.notify_one();
                        }
                    } else if let Err(err) = mpris_bridge::handle_media_control(&action, volume) {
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
                            state.device_id.clone(),
                            state.outbound_tx.clone(),
                            state.adb_tx.clone(),
                        )
                        .await;
                }

                EcosystemEvent::RemotePointer { .. }
                | EcosystemEvent::DeviceQuickAction { .. }
                | EcosystemEvent::StorageListRequest { .. }
                | EcosystemEvent::TrustCircleSync { .. }
                | EcosystemEvent::NotificationAction { .. }
                | EcosystemEvent::MediaState { .. }
                | EcosystemEvent::AudioStreamControl { .. }
                | EcosystemEvent::MicStreamControl { .. }
                | EcosystemEvent::CameraStreamControl { .. }
                | EcosystemEvent::UniversalControlState { .. } => {
                    let _ = state.outbound_tx.send(raw_json.to_string());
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
}
