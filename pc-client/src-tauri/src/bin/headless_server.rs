//! Headless real PC Hub server binary for live end-to-end security & protocol tests.
//! Runs the exact production `network_listener`, `pairing`, `secure_channel`, `transfer`,
//! and cast-only `media_server` modules on ephemeral `127.0.0.1` ports.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use pc_client_lib::media_server::{build_media_router, MediaRegistry, MediaServerState};
use pc_client_lib::network_listener::{serve_ecosystem_listener, ServiceState};
use pc_client_lib::pairing::{PairingManager, SessionTokenStore};
use pc_client_lib::transfer::{TransferManager, DEFAULT_MAX_TRANSFER_BYTES};
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use uuid::Uuid;

#[tokio::main]
async fn main() {
    let temp_root = std::env::var("ECOSYSTEM_TEST_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir().join(format!("eco-headless-{}", Uuid::new_v4())));
    let cfg_dir = temp_root.join("config");
    let upload_dir = temp_root.join("uploads");
    let _ = std::fs::create_dir_all(&cfg_dir);
    let _ = std::fs::create_dir_all(&upload_dir);

    let max_bytes: u64 = std::env::var("ECOSYSTEM_MAX_TRANSFER_BYTES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_MAX_TRANSFER_BYTES);

    let pairing = Arc::new(PairingManager::new_in_dir(cfg_dir));
    pairing.set_require_confirmation(false);
    let pin = if std::env::var("ECOSYSTEM_OPEN_PAIRING").as_deref() == Ok("1") {
        pairing.enable_pairing_mode(120)
    } else {
        String::new()
    };

    let sessions = Arc::new(SessionTokenStore::new());
    let transfers = Arc::new(TransferManager::new(upload_dir.clone(), max_bytes));
    let media_registry = MediaRegistry::default();
    let (outbound_tx, _) = broadcast::channel::<String>(64);

    let ws_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind ws");
    let ws_port = ws_listener.local_addr().unwrap().port();

    let http_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind http");
    let http_port = http_listener.local_addr().unwrap().port();

    let state = Arc::new(ServiceState::new_headless(
        pairing.device_id(),
        "Headless-PC-Hub".to_string(),
        ws_port,
        Arc::clone(&pairing),
        Arc::clone(&sessions),
        Arc::clone(&transfers),
        media_registry.clone(),
        outbound_tx,
    ));

    let http_router = build_media_router(MediaServerState {
        registry: media_registry,
        guest_remote: None,
        guest_input_sink: None,
    });

    tokio::spawn(async move {
        let _ = axum::serve(
            http_listener,
            http_router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });

    let ready = serde_json::json!({
        "ws_port": ws_port,
        "http_port": http_port,
        "device_id": pairing.device_id(),
        "fingerprint": pairing.fingerprint(),
        "public_key": pairing.public_key_b64(),
        "pin": pin,
        "upload_dir": upload_dir.to_string_lossy(),
    });
    println!("HEADLESS_READY {}", ready);

    let _ = serve_ecosystem_listener(ws_listener, state).await;
}
