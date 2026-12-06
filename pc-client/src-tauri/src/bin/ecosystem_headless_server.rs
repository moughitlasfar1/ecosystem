//! Persistent Ecosystem Headless Node Daemon for Linux (`ecosystem-headless.service`).
//!
//! Runs the production WebSocket server (`:8900`), LAN HTTP media server (`:8901`),
//! mDNS `_ecosystem._tcp.local.` advertiser, event-driven PipeWire/MPRIS watcher,
//! and best-effort clipboard monitor without requiring the Tauri GUI window.

use std::net::SocketAddr;
use std::sync::Arc;

use pc_client_lib::clipboard_watcher;
use pc_client_lib::discovery::DiscoveryAdvertiser;
use pc_client_lib::media_server::{self, build_media_router, MediaRegistry, MediaServerState};
use pc_client_lib::mpris_bridge;
use pc_client_lib::network_listener::{start_ecosystem_listener, ServiceState};
use pc_client_lib::pairing::{PairingManager, SessionTokenStore};
use pc_client_lib::transfer::{TransferManager, DEFAULT_MAX_TRANSFER_BYTES};
use pc_client_lib::trust_circle::TrustCircleManager;
use pc_client_lib::{MEDIA_PORT, WS_PORT};
use tokio::net::TcpListener;
use tokio::sync::broadcast;

#[tokio::main]
async fn main() {
    let pairing = Arc::new(PairingManager::new());
    let device_id = pairing.device_id();
    let device_name = hostname::get()
        .ok()
        .and_then(|s| s.into_string().ok())
        .unwrap_or_else(|| "Ecosystem-PC".to_string());

    let (outbound_tx, _) = broadcast::channel::<String>(64);
    let media_registry = MediaRegistry::default();
    let sessions = Arc::new(SessionTokenStore::new());
    let transfers = Arc::new(TransferManager::new(
        media_server::received_dir(),
        DEFAULT_MAX_TRANSFER_BYTES,
    ));

    let _advertiser = DiscoveryAdvertiser::start(
        &device_id,
        &device_name,
        WS_PORT,
        &pairing.fingerprint(),
    )
    .map_err(|err| eprintln!("[Ecosystem][Headless][mDNS] Failed to advertise: {:?}", err))
    .ok();

    let trust_circle = Arc::new(TrustCircleManager::new(
        &device_id,
        &device_name,
        &pairing.public_key_b64(),
    ));
    for peer in pairing.list_peers() {
        let already = trust_circle
            .status()
            .members
            .iter()
            .any(|m| m.device_id == peer.device_id && m.device_pubkey == peer.public_key);
        if !already {
            trust_circle.issue_certificate(
                &peer.device_id,
                &peer.device_name,
                &peer.device_type,
                &peer.public_key,
            );
        }
    }

    let service_state = Arc::new(ServiceState::new(
        device_id.clone(),
        device_name.clone(),
        WS_PORT,
        Arc::clone(&pairing),
        Arc::clone(&trust_circle),
        Arc::clone(&sessions),
        Arc::clone(&transfers),
        media_registry.clone(),
        outbound_tx.clone(),
    ));

    let cb_device = device_id.clone();
    let cb_handle = Arc::clone(&service_state.clipboard);
    let cb_echo = Arc::clone(&service_state.last_remote_clipboard);
    let cb_history = Arc::clone(&service_state.clipboard_history);
    let cb_tx = outbound_tx.clone();
    tokio::spawn(async move {
        clipboard_watcher::start_clipboard_watcher(
            cb_device,
            cb_handle,
            cb_echo,
            cb_history,
            cb_tx,
        )
        .await;
    });

    let mpris_device = device_id.clone();
    let mpris_state = Arc::clone(&service_state.current_media);
    let mpris_tx = outbound_tx.clone();
    tokio::spawn(async move {
        mpris_bridge::start_mpris_watcher(mpris_device, mpris_state, mpris_tx).await;
    });

    if let Ok(http_listener) = TcpListener::bind(("0.0.0.0", MEDIA_PORT)).await {
        let router = build_media_router(MediaServerState {
            registry: media_registry,
            guest_remote: None,
            guest_input_sink: None,
        });
        tokio::spawn(async move {
            let _ = axum::serve(
                http_listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });
    } else {
        eprintln!(
            "[Ecosystem][Headless] Port {} already in use; HTTP media endpoint skipped",
            MEDIA_PORT
        );
    }

    println!(
        "[Ecosystem][Headless] Node '{}' ({}) listening on 0.0.0.0:{}",
        device_name, device_id, WS_PORT
    );
    if let Err(err) = start_ecosystem_listener(WS_PORT, service_state).await {
        eprintln!("[Ecosystem][Headless] Listener exited: {}", err);
        std::process::exit(1);
    }
}
