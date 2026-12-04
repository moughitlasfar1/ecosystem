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
use crate::secure_channel::{EphemeralKeypair, SecureChannel};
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

    /// Headless service state (no GUI/Wayland/ADB side effects) for real-binary E2E testing.
    pub fn new_headless(
        device_id: String,
        device_name: String,
        ws_port: u16,
        pairing: Arc<PairingManager>,
        sessions: Arc<SessionTokenStore>,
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
    serve_ecosystem_listener(listener, state).await
}

pub async fn serve_ecosystem_listener(
    listener: TcpListener,
    state: Arc<ServiceState>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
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
    server_nonce: [u8; 32],
    ephemeral: Option<EphemeralKeypair>,
    channel: Option<SecureChannel>,
    authenticated_device_id: Option<String>,
    session_token: Option<String>,
}

impl ConnectionAuth {
    fn new() -> (Self, [u8; 32], String) {
        let server_nonce = generate_challenge_nonce();
        let ephemeral = EphemeralKeypair::generate();
        let eph_pub_bytes = ephemeral.public_bytes();
        let eph_pub_b64 = ephemeral.public_b64();
        (
            Self {
                server_nonce,
                ephemeral: Some(ephemeral),
                channel: None,
                authenticated_device_id: None,
                session_token: None,
            },
            eph_pub_bytes,
            eph_pub_b64,
        )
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
    let (mut auth, eph_pub_bytes, eph_pub_b64) = ConnectionAuth::new();

    // 1) Announce PC identity metadata (SHA-256 fingerprint)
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

    // 2) Mutual-auth challenge: server signs (server_id || server_nonce || server_ephemeral_x25519_pub)
    let server_sig = state
        .pairing
        .sign_server_handshake(&auth.server_nonce, &eph_pub_bytes);
    let challenge = WireEnvelope::new(
        state.device_id.clone(),
        EcosystemEvent::AuthChallenge {
            nonce: BASE64.encode(auth.server_nonce),
            ephemeral_pubkey: eph_pub_b64,
            server_pubkey: state.pairing.public_key_b64(),
            server_signature: server_sig,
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
                            let Ok(outer) = serde_json::from_str::<WireEnvelope>(&text) else {
                                eprintln!("[Ecosystem] Ignored malformed outer frame");
                                continue;
                            };

                            // Phase A: Before encrypted channel is established, ONLY `key_exchange` is accepted
                            if auth.channel.is_none() {
                                match outer.event {
                                    EcosystemEvent::KeyExchange {
                                        ephemeral_pubkey,
                                        client_nonce,
                                    } => {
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
                                        ) {
                                            Ok(ch) => {
                                                auth.channel = Some(ch);
                                            }
                                            Err(err) => {
                                                eprintln!("[Ecosystem][Security] Key exchange failed: {}", err);
                                                break;
                                            }
                                        }
                                    }
                                    _ => {
                                        // Strictly block any plaintext command/auth before X25519 encrypted channel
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

                            match serde_json::from_str::<WireEnvelope>(&decrypted_json) {
                                Ok(inner_env) => {
                                    if let Some(reply) = process_envelope_async(
                                        inner_env,
                                        &decrypted_json,
                                        &state,
                                        &mut auth,
                                    )
                                    .await
                                    {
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
                                    }
                                }
                                Err(err) => {
                                    eprintln!("[Ecosystem] Ignored malformed decrypted message: {}", err);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                outbound = outbound_rx.recv() => {
                    // Never leak broadcasts to unauthenticated or revoked sockets; encrypt on the wire!
                    if let Some(authed_id) = auth.authenticated_device_id.as_deref() {
                        if !state.pairing.is_trusted(authed_id) {
                            break;
                        }
                        if let Ok(serialized) = outbound {
                            // Respect per-device clipboard permission on outbound clipboard sync too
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

    if let Some(token) = auth.session_token.take() {
        state.sessions.revoke(&token);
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
    let source_device_id = envelope.device_id.clone();
    let timestamp = envelope.timestamp;
    let channel_binding = *auth.channel.as_ref()?.channel_binding();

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
                    auth.authenticated_device_id = Some(peer.device_id.clone());
                    auth.session_token = Some(token.clone());
                    println!(
                        "[Ecosystem][Auth] Mutually authenticated peer: {} ({})",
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
            let fingerprint = match state.pairing.validate_pair_credentials(
                &pin,
                &public_key,
                &signature,
                &channel_binding,
            ) {
                Ok(fp) => fp,
                Err(reason) => {
                    return Some(WireEnvelope::new(
                        state.device_id.clone(),
                        EcosystemEvent::PairResponse {
                            accepted: false,
                            public_key: None,
                            session_token: None,
                            reason: Some(reason),
                        },
                    ));
                }
            };

            // Require explicit interactive confirmation on PC ("Pair Pixel? Fingerprint ab12...")
            let rx = state.pairing.request_user_approval(
                source_device_id.clone(),
                device_name.clone(),
                device_type.clone(),
                fingerprint.clone(),
                timestamp,
            );

            let approval = tokio::time::timeout(std::time::Duration::from_secs(45), rx).await;
            let granted_perms = match approval {
                Ok(Ok(Some(perms))) => perms,
                Ok(Ok(None)) => {
                    return Some(WireEnvelope::new(
                        state.device_id.clone(),
                        EcosystemEvent::PairResponse {
                            accepted: false,
                            public_key: None,
                            session_token: None,
                            reason: Some("Pairing denied by user on PC".to_string()),
                        },
                    ));
                }
                _ => {
                    state.pairing.cancel_pending_pair(&source_device_id);
                    return Some(WireEnvelope::new(
                        state.device_id.clone(),
                        EcosystemEvent::PairResponse {
                            accepted: false,
                            public_key: None,
                            session_token: None,
                            reason: Some("Pairing confirmation timed out on PC".to_string()),
                        },
                    ));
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
            );
            if let Some(prev) = auth.session_token.take() {
                state.sessions.revoke(&prev);
            }
            let token = state.sessions.issue(&peer.device_id);
            auth.authenticated_device_id = Some(peer.device_id.clone());
            auth.session_token = Some(token.clone());
            println!(
                "[Ecosystem] Approved & paired peer: {} ({}, fp: {})",
                peer.device_name, peer.device_id, peer.fingerprint
            );
            return Some(WireEnvelope::new(
                state.device_id.clone(),
                EcosystemEvent::PairResponse {
                    accepted: true,
                    public_key: Some(state.pairing.public_key_b64()),
                    session_token: Some(token),
                    reason: None,
                },
            ));
        }

        EcosystemEvent::DiscoveryBeacon { .. }
        | EcosystemEvent::AuthChallenge { .. }
        | EcosystemEvent::KeyExchange { .. }
        | EcosystemEvent::EncryptedFrame { .. }
        | EcosystemEvent::AuthResult { .. }
        | EcosystemEvent::PairResponse { .. }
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
            };

            // Enforce per-device granular permissions (`input`, `clipboard`, `files`)
            let required_perm_denied = match &other_event {
                EcosystemEvent::MouseMove { .. }
                | EcosystemEvent::MouseClick { .. }
                | EcosystemEvent::MouseScroll { .. }
                | EcosystemEvent::TextInput { .. }
                | EcosystemEvent::KeyAction { .. }
                | EcosystemEvent::LaunchApp { .. } => {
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
                _ => None,
            };

            if let Some(err_code) = required_perm_denied {
                eprintln!(
                    "[Ecosystem][Security] Blocked {} for device_id={}",
                    err_code, source_device_id
                );
                return seq.map(|ack_seq| {
                    WireEnvelope::new(
                        state.device_id.clone(),
                        EcosystemEvent::Ack {
                            ack_seq,
                            status: "error".to_string(),
                            error: Some(err_code.to_string()),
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
    use crate::pairing::{verify_ed25519_signature, PeerPermissions};
    use crate::secure_channel::server_handshake_transcript;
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

    async fn client_handshake(
        ws: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        client_id: &str,
    ) -> SecureChannel {
        let beacon: WireEnvelope =
            serde_json::from_str(&ws.next().await.unwrap().unwrap().into_text().unwrap()).unwrap();
        assert!(matches!(beacon.event, EcosystemEvent::DiscoveryBeacon { .. }));

        let challenge: WireEnvelope =
            serde_json::from_str(&ws.next().await.unwrap().unwrap().into_text().unwrap()).unwrap();
        let (nonce_b64, srv_eph_b64, srv_pub_b64, srv_sig_b64) = match challenge.event {
            EcosystemEvent::AuthChallenge {
                nonce,
                ephemeral_pubkey,
                server_pubkey,
                server_signature,
            } => (nonce, ephemeral_pubkey, server_pubkey, server_signature),
            other => panic!("expected auth_challenge, got {:?}", other),
        };

        let srv_nonce: [u8; 32] = BASE64.decode(&nonce_b64).unwrap().try_into().unwrap();
        let srv_eph_pub: [u8; 32] = BASE64.decode(&srv_eph_b64).unwrap().try_into().unwrap();
        let srv_ed_pub: [u8; 32] = BASE64.decode(&srv_pub_b64).unwrap().try_into().unwrap();

        // Mutual auth: verify server Ed25519 signature over handshake transcript!
        let transcript =
            server_handshake_transcript(&challenge.device_id, &srv_nonce, &srv_eph_pub);
        verify_ed25519_signature(&srv_pub_b64, &transcript, &srv_sig_b64)
            .expect("server mutual-auth signature must verify");

        let cli_eph = EphemeralKeypair::generate();
        let cli_nonce = generate_challenge_nonce();
        let kex = WireEnvelope::new(
            client_id,
            EcosystemEvent::KeyExchange {
                ephemeral_pubkey: cli_eph.public_b64(),
                client_nonce: BASE64.encode(cli_nonce),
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
        assert!(format!("{:?}", err).contains("403"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn encrypted_mutual_auth_approval_permissions_and_revocation() {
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

        // 1) Plaintext command before key_exchange must be rejected with encryption_required
        let (mut ws_plain, _) = connect_async(format!("ws://{}/", addr)).await.unwrap();
        let _b = ws_plain.next().await;
        let _c = ws_plain.next().await;
        let plain_move = WireEnvelope::new(
            "attacker-1",
            EcosystemEvent::MouseMove { dx: 5.0, dy: 5.0 },
        )
        .with_seq(1);
        ws_plain
            .send(Message::Text(serde_json::to_string(&plain_move).unwrap()))
            .await
            .unwrap();
        let plain_ack: WireEnvelope = serde_json::from_str(
            &ws_plain.next().await.unwrap().unwrap().into_text().unwrap(),
        )
        .unwrap();
        assert!(matches!(
            plain_ack.event,
            EcosystemEvent::Ack {
                ref status,
                ref error,
                ..
            } if status == "error" && error.as_deref() == Some("encryption_required")
        ));
        let _ = ws_plain.close(None).await;

        // 2) Encrypted connection without auth cannot inject input
        let (mut ws, _) = connect_async(format!("ws://{}/", addr)).await.unwrap();
        let mut ch = client_handshake(&mut ws, "trusted-phone-1").await;

        let unauth_move = WireEnvelope::new(
            "trusted-phone-1",
            EcosystemEvent::TextInput {
                text: "rm -rf /".to_string(),
            },
        )
        .with_seq(2);
        send_enc(&mut ws, &mut ch, &unauth_move).await;
        let unauth_ack = recv_enc(&mut ws, &mut ch).await;
        assert!(matches!(
            unauth_ack.event,
            EcosystemEvent::Ack {
                ack_seq: 2,
                ref status,
                ref error
            } if status == "error" && error.as_deref() == Some("unauthenticated")
        ));
        assert!(input_rx.try_recv().is_err());
        assert!(adb_rx.try_recv().is_err());

        // 3) Enable 2-minute pairing window + interactive user confirmation with input=false!
        let pin = state.pairing.enable_pairing_mode(120);
        let client_key = SigningKey::generate(&mut OsRng);
        let pub_b64 = BASE64.encode(client_key.verifying_key().to_bytes());
        let sig_b64 = BASE64.encode(client_key.sign(ch.channel_binding()).to_bytes());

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
        send_enc(&mut ws, &mut ch, &pair_env).await;

        // Simulate user clicking "Approve" in PC UI with input=false, clipboard=true, files=false
        let st_approve = Arc::clone(&state);
        tokio::spawn(async move {
            for _ in 0..40 {
                if !st_approve.pairing.list_pending_pairs().is_empty() {
                    st_approve.pairing.resolve_pending_pair(
                        "trusted-phone-1",
                        true,
                        Some(PeerPermissions {
                            input: false,
                            clipboard: true,
                            files: false,
                        }),
                    );
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        });

        let pair_resp = recv_enc(&mut ws, &mut ch).await;
        let session_token = match pair_resp.event {
            EcosystemEvent::PairResponse {
                accepted,
                session_token,
                ..
            } => {
                assert!(accepted);
                session_token.expect("session_token issued")
            }
            other => panic!("expected pair_response, got {:?}", other),
        };

        // 4) Per-device permissions: input=false MUST block mouse_move!
        let denied_move = WireEnvelope::new(
            "trusted-phone-1",
            EcosystemEvent::MouseMove { dx: 2.0, dy: 2.0 },
        )
        .with_seq(3);
        send_enc(&mut ws, &mut ch, &denied_move).await;
        let denied_ack = recv_enc(&mut ws, &mut ch).await;
        assert!(matches!(
            denied_ack.event,
            EcosystemEvent::Ack {
                ack_seq: 3,
                ref status,
                ref error
            } if status == "error" && error.as_deref() == Some("permission_denied:input")
        ));
        assert!(input_rx.try_recv().is_err());

        // Enable input permission -> mouse_move now succeeds
        state.pairing.update_peer_permissions(
            "trusted-phone-1",
            PeerPermissions {
                input: true,
                clipboard: true,
                files: true,
            },
        );
        let ok_move = WireEnvelope::new(
            "trusted-phone-1",
            EcosystemEvent::MouseMove { dx: 2.0, dy: 2.0 },
        )
        .with_seq(4);
        send_enc(&mut ws, &mut ch, &ok_move).await;
        let ok_ack = recv_enc(&mut ws, &mut ch).await;
        assert!(matches!(
            ok_ack.event,
            EcosystemEvent::Ack {
                ack_seq: 4,
                ref status,
                ..
            } if status == "ok"
        ));
        assert!(input_rx.try_recv().is_ok());

        // 5) Live revocation blocks subsequent commands & revokes :8901 token
        assert!(state.pairing.revoke_peer("trusted-phone-1"));
        state.sessions.revoke_device("trusted-phone-1");
        assert!(state.sessions.validate(&session_token).is_none());

        let post_revoke = WireEnvelope::new(
            "trusted-phone-1",
            EcosystemEvent::MouseMove { dx: 1.0, dy: 1.0 },
        )
        .with_seq(5);
        send_enc(&mut ws, &mut ch, &post_revoke).await;
        let rev_ack = recv_enc(&mut ws, &mut ch).await;
        assert!(matches!(
            rev_ack.event,
            EcosystemEvent::Ack {
                ack_seq: 5,
                ref status,
                ref error
            } if status == "error" && error.as_deref() == Some("unauthenticated")
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
