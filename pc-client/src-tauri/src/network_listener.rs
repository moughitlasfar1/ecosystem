use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use arboard::Clipboard;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use enigo::{Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc};
use tokio_tungstenite::accept_hdr_async;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::Message;

use crate::pairing::{generate_challenge_nonce, PairingManager, SessionTokenStore};
use crate::protocol::{EcosystemEvent, WireEnvelope};
use crate::tv_adb_bridge::{self, DeviceCommand, DeviceTarget};
#[cfg(target_os = "linux")]
use crate::wayland_ei::{self, WaylandEiDriver};

const MAX_RECENT_NOTIFICATIONS: usize = 25;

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
    pub pairing: Arc<PairingManager>,
    pub sessions: Arc<SessionTokenStore>,
    pub outbound_tx: broadcast::Sender<String>,
    pub notifications: Mutex<VecDeque<MirroredNotification>>,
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
                        // Coalesce any queued relative moves for ultra-low-latency cursor tracking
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
    pub fn new(
        device_id: String,
        device_name: String,
        ws_port: u16,
        pairing: Arc<PairingManager>,
        sessions: Arc<SessionTokenStore>,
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
            pairing,
            sessions,
            outbound_tx,
            notifications: Mutex::new(VecDeque::with_capacity(MAX_RECENT_NOTIFICATIONS)),
        }
    }

    #[cfg(test)]
    fn new_dry_run(
        pairing: Arc<PairingManager>,
        sessions: Arc<SessionTokenStore>,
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
            pairing,
            sessions,
            outbound_tx,
            notifications: Mutex::new(VecDeque::with_capacity(MAX_RECENT_NOTIFICATIONS)),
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

    pub fn clear_notifications(&self) {
        if let Ok(mut q) = self.notifications.lock() {
            q.clear();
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

    while let Ok((stream, peer_addr)) = listener.accept().await {
        // Disable Nagle's algorithm so small input/remote frames dispatch with zero TCP buffering lag
        let _ = stream.set_nodelay(true);
        let state_clone = Arc::clone(&state);
        tokio::spawn(async move {
            println!("[Ecosystem] New peer connected: {}", peer_addr);
            if let Err(err) = handle_connection(stream, state_clone).await {
                eprintln!("[Ecosystem] Error with connection {}: {:?}", peer_addr, err);
            }
            println!("[Ecosystem] Peer disconnected: {}", peer_addr);
        });
    }

    Ok(())
}

struct ConnectionAuth {
    nonce: [u8; 32],
    authenticated_device_id: Option<String>,
    session_token: Option<String>,
}

impl ConnectionAuth {
    fn new() -> Self {
        Self {
            nonce: generate_challenge_nonce(),
            authenticated_device_id: None,
            session_token: None,
        }
    }

    fn is_authenticated(&self) -> bool {
        self.authenticated_device_id.is_some()
    }
}

async fn handle_connection(
    stream: TcpStream,
    state: Arc<ServiceState>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // Reject browser-originated WebSocket upgrades (native clients do not send an Origin header)
    let ws_stream = accept_hdr_async(stream, |req: &Request, response: Response| {
        if req.headers().contains_key("origin") {
            let mut err = ErrorResponse::new(Some("Browser Origin not permitted".to_string()));
            *err.status_mut() = StatusCode::FORBIDDEN;
            return Err(err);
        }
        Ok(response)
    })
    .await?;

    let (mut ws_write, mut ws_read) = ws_stream.split();
    let mut outbound_rx = state.outbound_tx.subscribe();
    let mut auth = ConnectionAuth::new();

    // Immediately announce PC metadata and a fresh 32-byte Ed25519 challenge nonce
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
        },
    );
    if let Ok(beacon_json) = serde_json::to_string(&beacon) {
        let _ = ws_write.send(Message::Text(beacon_json)).await;
    }

    let challenge = WireEnvelope::new(
        state.device_id.clone(),
        EcosystemEvent::AuthChallenge {
            nonce: BASE64.encode(auth.nonce),
        },
    );
    if let Ok(challenge_json) = serde_json::to_string(&challenge) {
        let _ = ws_write.send(Message::Text(challenge_json)).await;
    }

    let loop_result: Result<(), Box<dyn std::error::Error + Send + Sync>> = async {
        loop {
            tokio::select! {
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
                        Message::Text(text) => {
                            match serde_json::from_str::<WireEnvelope>(&text) {
                                Ok(envelope) => {
                                    if let Some(reply) = process_envelope(envelope, &text, &state, &mut auth) {
                                        if let Ok(reply_json) = serde_json::to_string(&reply) {
                                            ws_write.send(Message::Text(reply_json)).await?;
                                        }
                                    }
                                }
                                Err(err) => {
                                    eprintln!("[Ecosystem] Ignored malformed message: {}", err);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                outbound = outbound_rx.recv() => {
                    // Never leak clipboard/notifications/cast broadcasts to unauthenticated sockets
                    if auth.is_authenticated() {
                        if let Ok(serialized) = outbound {
                            ws_write.send(Message::Text(serialized)).await?;
                        }
                    }
                }
            }
        }
        Ok(())
    }
    .await;

    // Revoke this connection's :8901 HTTP Bearer token immediately on disconnect
    if let Some(token) = auth.session_token.take() {
        state.sessions.revoke(&token);
    }

    loop_result
}

fn process_envelope(
    envelope: WireEnvelope,
    raw_json: &str,
    state: &Arc<ServiceState>,
    auth: &mut ConnectionAuth,
) -> Option<WireEnvelope> {
    let seq = envelope.seq;
    let source_device_id = envelope.device_id.clone();
    let timestamp = envelope.timestamp;

    // Pre-authentication handshake messages (ONLY these two are permitted before auth)
    match envelope.event {
        EcosystemEvent::AuthResponse { signature } => {
            let reply = match state.pairing.verify_trusted_peer_signature(
                &source_device_id,
                &auth.nonce,
                &signature,
            ) {
                Ok(peer) => {
                    if let Some(prev) = auth.session_token.take() {
                        state.sessions.revoke(&prev);
                    }
                    let token = state.sessions.issue(&peer.device_id);
                    auth.authenticated_device_id = Some(peer.device_id.clone());
                    auth.session_token = Some(token.clone());
                    println!(
                        "[Ecosystem][Auth] Authenticated paired peer: {} ({})",
                        peer.device_name, peer.device_id
                    );
                    EcosystemEvent::AuthResult {
                        authenticated: true,
                        session_token: Some(token),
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
                        reason: Some(reason),
                    }
                }
            };
            return Some(WireEnvelope::new(state.device_id.clone(), reply));
        }

        EcosystemEvent::PairRequest {
            pin,
            device_name,
            device_type,
            public_key,
            signature,
        } => {
            let response = match state.pairing.verify_and_pair(
                &pin,
                source_device_id,
                device_name,
                device_type,
                public_key,
                &signature,
                &auth.nonce,
                timestamp,
            ) {
                Ok(peer) => {
                    if let Some(prev) = auth.session_token.take() {
                        state.sessions.revoke(&prev);
                    }
                    let token = state.sessions.issue(&peer.device_id);
                    auth.authenticated_device_id = Some(peer.device_id.clone());
                    auth.session_token = Some(token.clone());
                    println!(
                        "[Ecosystem] Paired and authenticated peer: {} ({})",
                        peer.device_name, peer.device_id
                    );
                    EcosystemEvent::PairResponse {
                        accepted: true,
                        public_key: Some(state.pairing.public_key_b64()),
                        session_token: Some(token),
                        reason: None,
                    }
                }
                Err(reason) => EcosystemEvent::PairResponse {
                    accepted: false,
                    public_key: None,
                    session_token: None,
                    reason: Some(reason),
                },
            };
            return Some(WireEnvelope::new(state.device_id.clone(), response));
        }

        EcosystemEvent::DiscoveryBeacon { .. }
        | EcosystemEvent::AuthChallenge { .. }
        | EcosystemEvent::AuthResult { .. }
        | EcosystemEvent::PairResponse { .. }
        | EcosystemEvent::Ack { .. } => return None,

        other_event => {
            // Strict authentication gate: reject any operational event from unauthenticated or spoofed peers
            let is_valid_session = match auth.authenticated_device_id.as_deref() {
                Some(authed_id) => {
                    authed_id == source_device_id && state.pairing.is_trusted(authed_id)
                }
                None => false,
            };

            if !is_valid_session {
                eprintln!(
                    "[Ecosystem][Security] Blocked unauthenticated event from device_id={}",
                    source_device_id
                );
                return seq.map(|ack_seq| {
                    WireEnvelope::new(
                        state.device_id.clone(),
                        EcosystemEvent::Ack {
                            ack_seq,
                            status: "error".to_string(),
                            error: Some("unauthenticated".to_string()),
                        },
                    )
                });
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

                EcosystemEvent::ClipboardSync { payload, .. } => {
                    if let Ok(mut last_remote) = state.last_remote_clipboard.lock() {
                        *last_remote = Some(payload.clone());
                    }
                    if let Ok(mut guard) = state.clipboard.lock() {
                        if let Some(ref mut clipboard) = *guard {
                            let _ = clipboard.set_text(payload);
                            println!("[Ecosystem] Synced remote payload to PC clipboard");
                        }
                    }
                }

                EcosystemEvent::KeyAction { key } => {
                    // Route TV remote commands directly to Android TV (ADB hardware keyevent + TV relay)
                    // instead of accidentally pressing keys on the PC desktop.
                    if tv_adb_bridge::is_tv_remote_key(&key) {
                        if let Some(keycode) = tv_adb_bridge::tv_key_to_android_keycode(&key) {
                            let _ = state.adb_tx.send(DeviceCommand::KeyCode {
                                target: DeviceTarget::Tv,
                                code: keycode,
                            });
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
                                notification_id,
                                device_id: source_device_id,
                                package_name,
                                app_name: app_name.clone(),
                                title: title.clone(),
                                body: body.clone(),
                                category,
                                timestamp,
                            });
                            println!("[Ecosystem][Notify] {}: {} - {}", app_name, title, body);
                        }
                    }
                    let _ = state.outbound_tx.send(raw_json.to_string());
                }

                EcosystemEvent::CastIntent { .. } => {
                    // Relay LAN cast intents from Phone/PC to connected Android TV receivers
                    let _ = state.outbound_tx.send(raw_json.to_string());
                }

                _ => {}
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
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use rand::rngs::OsRng;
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
        let pairing = Arc::new(PairingManager::new_in_dir(dir.clone()));
        let sessions = Arc::new(SessionTokenStore::new());
        let (state, input_rx, adb_rx) = ServiceState::new_dry_run(pairing, sessions);
        (Arc::new(state), input_rx, adb_rx, dir)
    }

    #[tokio::test]
    async fn browser_origin_header_is_rejected_with_403() {
        let (state, _input_rx, _adb_rx, dir) = test_state();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server_state = Arc::clone(&state);
        tokio::spawn(async move {
            if let Ok((stream, _)) = listener.accept().await {
                let _ = handle_connection(stream, server_state).await;
            }
        });

        let mut req = format!("ws://{}/", addr).into_client_request().unwrap();
        req.headers_mut()
            .insert("Origin", "https://evil.example".parse().unwrap());
        let err = connect_async(req)
            .await
            .expect_err("Browser origin must be rejected");
        let err_str = format!("{:?}", err);
        assert!(err_str.contains("403"), "expected 403, got: {}", err_str);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn unauthenticated_peer_cannot_inject_input_or_receive_broadcasts() {
        let (state, mut input_rx, mut adb_rx, dir) = test_state();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server_state = Arc::clone(&state);
        tokio::spawn(async move {
            loop {
                if let Ok((stream, _)) = listener.accept().await {
                    let st = Arc::clone(&server_state);
                    tokio::spawn(async move {
                        let _ = handle_connection(stream, st).await;
                    });
                }
            }
        });

        let (mut ws, _) = connect_async(format!("ws://{}/", addr)).await.unwrap();
        // Receive discovery_beacon + auth_challenge
        let msg1: WireEnvelope =
            serde_json::from_str(&ws.next().await.unwrap().unwrap().into_text().unwrap()).unwrap();
        assert!(matches!(msg1.event, EcosystemEvent::DiscoveryBeacon { .. }));
        let msg2: WireEnvelope =
            serde_json::from_str(&ws.next().await.unwrap().unwrap().into_text().unwrap()).unwrap();
        let nonce_b64 = match msg2.event {
            EcosystemEvent::AuthChallenge { nonce } => nonce,
            other => panic!("expected auth_challenge, got {:?}", other),
        };
        let nonce = BASE64.decode(&nonce_b64).unwrap();

        // Attempt mouse_move, text_input, and launch_app WITHOUT authenticating
        for (seq, event) in [
            (1, EcosystemEvent::MouseMove { dx: 10.0, dy: 5.0 }),
            (
                2,
                EcosystemEvent::TextInput {
                    text: "rm -rf /".to_string(),
                },
            ),
            (
                3,
                EcosystemEvent::LaunchApp {
                    package_name: "com.example.app".to_string(),
                    app_name: None,
                },
            ),
        ] {
            let env = WireEnvelope::new("attacker-1", event).with_seq(seq);
            ws.send(Message::Text(serde_json::to_string(&env).unwrap()))
                .await
                .unwrap();
            let ack: WireEnvelope =
                serde_json::from_str(&ws.next().await.unwrap().unwrap().into_text().unwrap())
                    .unwrap();
            match ack.event {
                EcosystemEvent::Ack {
                    ack_seq,
                    status,
                    error,
                } => {
                    assert_eq!(ack_seq, seq);
                    assert_eq!(status, "error");
                    assert_eq!(error.as_deref(), Some("unauthenticated"));
                }
                other => panic!("expected error ack, got {:?}", other),
            }
        }

        // Verify zero commands reached input or ADB workers
        assert!(input_rx.try_recv().is_err());
        assert!(adb_rx.try_recv().is_err());

        // Now legitimately pair with Ed25519 proof-of-possession + PIN
        let client_key = SigningKey::generate(&mut OsRng);
        let pub_b64 = BASE64.encode(client_key.verifying_key().to_bytes());
        let sig_b64 = BASE64.encode(client_key.sign(&nonce).to_bytes());
        let pin = state.pairing.current_pin();

        let pair_env = WireEnvelope::new(
            "trusted-phone-1",
            EcosystemEvent::PairRequest {
                pin,
                device_name: "Pixel".to_string(),
                device_type: "phone".to_string(),
                public_key: pub_b64,
                signature: sig_b64,
            },
        );
        ws.send(Message::Text(serde_json::to_string(&pair_env).unwrap()))
            .await
            .unwrap();
        let pair_resp: WireEnvelope =
            serde_json::from_str(&ws.next().await.unwrap().unwrap().into_text().unwrap()).unwrap();
        let session_token = match pair_resp.event {
            EcosystemEvent::PairResponse {
                accepted,
                session_token,
                ..
            } => {
                assert!(accepted);
                session_token.expect("session_token issued on pair")
            }
            other => panic!("expected pair_response, got {:?}", other),
        };
        assert_eq!(
            state.sessions.validate(&session_token).as_deref(),
            Some("trusted-phone-1")
        );

        // Now authenticated mouse_move MUST succeed
        let ok_move = WireEnvelope::new(
            "trusted-phone-1",
            EcosystemEvent::MouseMove { dx: 3.0, dy: -2.0 },
        )
        .with_seq(4);
        ws.send(Message::Text(serde_json::to_string(&ok_move).unwrap()))
            .await
            .unwrap();
        let ok_ack: WireEnvelope =
            serde_json::from_str(&ws.next().await.unwrap().unwrap().into_text().unwrap()).unwrap();
        assert!(matches!(
            ok_ack.event,
            EcosystemEvent::Ack {
                ack_seq: 4,
                ref status,
                ..
            } if status == "ok"
        ));
        assert!(input_rx.try_recv().is_ok());

        // Reconnect and authenticate with Ed25519 auth_response (zero PIN!)
        let _ = ws.close(None).await;
        let (mut ws2, _) = connect_async(format!("ws://{}/", addr)).await.unwrap();
        let _beacon = ws2.next().await.unwrap().unwrap();
        let ch2: WireEnvelope =
            serde_json::from_str(&ws2.next().await.unwrap().unwrap().into_text().unwrap()).unwrap();
        let nonce2 = match ch2.event {
            EcosystemEvent::AuthChallenge { nonce } => BASE64.decode(&nonce).unwrap(),
            other => panic!("expected auth_challenge, got {:?}", other),
        };
        let auth_env = WireEnvelope::new(
            "trusted-phone-1",
            EcosystemEvent::AuthResponse {
                signature: BASE64.encode(client_key.sign(&nonce2).to_bytes()),
            },
        );
        ws2.send(Message::Text(serde_json::to_string(&auth_env).unwrap()))
            .await
            .unwrap();
        let auth_res: WireEnvelope =
            serde_json::from_str(&ws2.next().await.unwrap().unwrap().into_text().unwrap()).unwrap();
        assert!(matches!(
            auth_res.event,
            EcosystemEvent::AuthResult {
                authenticated: true,
                session_token: Some(_),
                ..
            }
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
