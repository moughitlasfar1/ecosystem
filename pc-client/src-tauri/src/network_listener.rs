use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use arboard::Clipboard;
use enigo::{Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc};
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;

use crate::pairing::PairingManager;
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
            outbound_tx,
            notifications: Mutex::new(VecDeque::with_capacity(MAX_RECENT_NOTIFICATIONS)),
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

async fn handle_connection(
    stream: TcpStream,
    state: Arc<ServiceState>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let ws_stream = accept_async(stream).await?;
    let (mut ws_write, mut ws_read) = ws_stream.split();
    let mut outbound_rx = state.outbound_tx.subscribe();

    // Immediately announce our stable PC identity so connected peers can recognize & auto-link us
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
                                if let Some(reply) = process_envelope(envelope, &text, &state) {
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
                if let Ok(serialized) = outbound {
                    ws_write.send(Message::Text(serialized)).await?;
                }
            }
        }
    }

    Ok(())
}

fn process_envelope(
    envelope: WireEnvelope,
    raw_json: &str,
    state: &Arc<ServiceState>,
) -> Option<WireEnvelope> {
    let seq = envelope.seq;
    let source_device_id = envelope.device_id.clone();
    let timestamp = envelope.timestamp;

    match envelope.event {
        EcosystemEvent::PairRequest {
            pin,
            device_name,
            device_type,
            public_key,
        } => {
            let response = match state.pairing.verify_and_pair(
                &pin,
                source_device_id,
                device_name,
                device_type,
                public_key,
                timestamp,
            ) {
                Ok(peer) => {
                    println!(
                        "[Ecosystem] Paired new peer: {} ({})",
                        peer.device_name, peer.device_id
                    );
                    EcosystemEvent::PairResponse {
                        accepted: true,
                        public_key: Some(state.pairing.public_key_b64()),
                        reason: None,
                    }
                }
                Err(reason) => EcosystemEvent::PairResponse {
                    accepted: false,
                    public_key: None,
                    reason: Some(reason),
                },
            };
            return Some(WireEnvelope::new(state.device_id.clone(), response));
        }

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

        EcosystemEvent::DiscoveryBeacon { .. }
        | EcosystemEvent::PairResponse { .. }
        | EcosystemEvent::Ack { .. } => {}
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
