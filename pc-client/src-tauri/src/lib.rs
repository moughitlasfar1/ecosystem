pub mod audio_bridge;
pub mod camera_bridge;
pub mod clipboard_watcher;
pub mod desk_companion;
pub mod desktop_notify;
pub mod discovery;
pub mod doctor;
pub mod dynamic_lock;
pub mod files_mount;
pub mod global_shortcut;
pub mod guest_remote;
pub mod input_engine;
pub mod media_server;
pub mod mic_bridge;
pub mod mpris_bridge;
pub mod network_listener;
pub mod pairing;
pub mod protocol;
pub mod screen_bridge;
pub mod secure_channel;
pub mod transfer;
pub mod tray;
pub mod trust_circle;
pub mod tv_adb_bridge;
pub mod tv_voice;
pub mod universal_control;
#[cfg(target_os = "linux")]
pub mod wayland_ei;
pub mod windows_bridge;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, State};
use tauri_plugin_autostart::ManagerExt;
use tokio::sync::broadcast;

use crate::audio_bridge::AudioSinkStatus;
use crate::camera_bridge::CameraStatus;
use crate::clipboard_watcher::ClipboardHistorySummary;
use crate::discovery::DiscoveryAdvertiser;
use crate::dynamic_lock::{BtPairedDevice, DynamicLockConfig, DynamicLockManager, DynamicLockStatus};
use crate::files_mount::{PhoneMountStatus, PixelMediaEndpoint};
use crate::guest_remote::{GuestRemoteManager, GuestRemoteStatus, DEFAULT_GUEST_TTL_SECS};
use crate::media_server::{MediaRegistry, SharedFileEntry};
use crate::mic_bridge::MicStatus;
use crate::mpris_bridge::MediaStateInfo;
use crate::network_listener::{
    DeviceTelemetryInfo, HandoffItem, MirroredNotification, PhoneStorageSnapshot, ServiceState,
    SessionCapability, SessionGrantsSnapshot, ThemeSyncState,
};
use crate::pairing::{
    FileConsentMode, PairedPeer, PairingManager, PeerPermissions, PendingPairInfo,
    SessionTokenStore, DEFAULT_PAIRING_WINDOW_SECS,
};
use crate::protocol::{EcosystemEvent, WireEnvelope};
use crate::screen_bridge::DisplayStreamStatus;
use crate::transfer::{
    PendingTransferPrompt, TransferManager, TransferSummary, DEFAULT_MAX_TRANSFER_BYTES,
};
use crate::trust_circle::{TrustCircleManager, TrustCircleStatus};
use crate::tv_adb_bridge::{AdbDeviceInfo, DeviceCommand, DeviceTarget, TvMediaStateInfo};
use crate::tv_voice::TvVoiceStatus;
use crate::universal_control::UniversalControlInfo;

pub const WS_PORT: u16 = 8900;
pub const MEDIA_PORT: u16 = 8901;

pub struct AppContext {
    pub device_id: String,
    pub device_name: String,
    pub pairing: Arc<PairingManager>,
    pub trust_circle: Arc<TrustCircleManager>,
    pub sessions: Arc<SessionTokenStore>,
    pub transfers: Arc<TransferManager>,
    pub service_state: Arc<ServiceState>,
    pub media_registry: MediaRegistry,
    pub guest_remote: Arc<GuestRemoteManager>,
    pub dynamic_lock: Arc<DynamicLockManager>,
    pub outbound_tx: broadcast::Sender<String>,
    pub advertiser: std::sync::Mutex<Option<DiscoveryAdvertiser>>,
}

#[derive(Serialize)]
pub struct HubStatus {
    pub device_id: String,
    pub device_name: String,
    pub app_version: String,
    pub ip: String,
    pub ws_port: u16,
    pub media_port: u16,
    pub display_backend: String,
    pub input_ready: bool,
    pub fingerprint: String,
    pub keyring_backend: String,
    pub autostart_enabled: bool,
    pub pairing_open: bool,
    pub pairing_remaining_secs: u64,
    pub pairing_pin: String,
    pub pairing_uri: String,
    pub pending_pairs: Vec<PendingPairInfo>,
    pub paired_peers: Vec<PairedPeer>,
    pub trust_circle: TrustCircleStatus,
    pub peer_telemetry: Vec<DeviceTelemetryInfo>,
    pub phone_storage: Option<PhoneStorageSnapshot>,
    pub last_capture_path: Option<String>,
    pub recent_notifications: Vec<MirroredNotification>,
    pub recent_handoffs: Vec<HandoffItem>,
    pub clipboard_history: Vec<ClipboardHistorySummary>,
    pub guest_remote: GuestRemoteStatus,
    pub current_media: Option<MediaStateInfo>,
    pub tv_media: Option<TvMediaStateInfo>,
    pub phone_media: Option<TvMediaStateInfo>,
    pub tv_voice: TvVoiceStatus,
    pub audio_sink: AudioSinkStatus,
    pub mic: MicStatus,
    pub camera: CameraStatus,
    pub display_stream: DisplayStreamStatus,
    pub universal_control: UniversalControlInfo,
    pub session_grants: SessionGrantsSnapshot,
    pub connected_peer_ids: Vec<String>,
    pub active_transfers: Vec<TransferSummary>,
    pub pending_transfers: Vec<PendingTransferPrompt>,
    pub theme_state: Option<ThemeSyncState>,
}

fn build_pairing_uri(
    ip: &str,
    port: u16,
    pin: &str,
    device_id: &str,
    device_name: &str,
    fingerprint: &str,
) -> String {
    format!(
        "ecosystem://pair?host={}&port={}&pin={}&id={}&name={}&fp={}",
        ip,
        port,
        pin,
        device_id,
        device_name.replace(' ', "%20"),
        fingerprint
    )
}

#[tauri::command]
fn get_hub_status(app: tauri::AppHandle, ctx: State<'_, AppContext>) -> HubStatus {
    let ip = local_ip_address::local_ip()
        .map(|addr| addr.to_string())
        .unwrap_or_else(|_| "127.0.0.1".to_string());
    let remaining = ctx.pairing.pairing_remaining_secs();
    let pairing_open = remaining > 0;
    let pin = ctx.pairing.current_pin().unwrap_or_default();
    let fingerprint = ctx.pairing.fingerprint();
    let pairing_uri = if pairing_open {
        build_pairing_uri(&ip, WS_PORT, &pin, &ctx.device_id, &ctx.device_name, &fingerprint)
    } else {
        String::new()
    };

    let clipboard_history = ctx.service_state.list_clipboard_history();
    let guest_remote = ctx.guest_remote.status(&ip, MEDIA_PORT);
    let autostart_enabled = app.autolaunch().is_enabled().unwrap_or(false);

    HubStatus {
        device_id: ctx.device_id.clone(),
        device_name: ctx.device_name.clone(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        ip,
        ws_port: WS_PORT,
        media_port: MEDIA_PORT,
        display_backend: ctx.service_state.display_backend.clone(),
        input_ready: ctx.service_state.is_input_ready(),
        fingerprint,
        keyring_backend: ctx.pairing.keyring_backend(),
        autostart_enabled,
        pairing_open,
        pairing_remaining_secs: remaining,
        pairing_pin: pin,
        pairing_uri,
        pending_pairs: ctx.pairing.list_pending_pairs(),
        paired_peers: ctx.pairing.list_peers(),
        trust_circle: ctx.trust_circle.status(),
        peer_telemetry: ctx.service_state.list_telemetry(),
        phone_storage: ctx.service_state.phone_storage(),
        last_capture_path: ctx.service_state.last_capture_path(),
        recent_notifications: ctx.service_state.list_notifications(),
        recent_handoffs: ctx.service_state.list_handoffs(),
        clipboard_history,
        guest_remote,
        current_media: ctx.service_state.current_media(),
        tv_media: ctx.service_state.tv_media(),
        phone_media: ctx.service_state.phone_media(),
        tv_voice: ctx.service_state.tv_voice.status(),
        audio_sink: ctx.service_state.audio.status(),
        mic: ctx.service_state.mic.status(),
        camera: ctx.service_state.camera.status(),
        display_stream: ctx.service_state.screen.status(),
        universal_control: ctx.service_state.universal_control.status(),
        session_grants: ctx.service_state.session_grants.snapshot(),
        connected_peer_ids: ctx.service_state.connected_peer_ids(),
        active_transfers: ctx.transfers.list_transfers(),
        pending_transfers: ctx.transfers.list_pending_prompts(),
        theme_state: ctx.service_state.theme_state(),
    }
}

#[tauri::command]
fn enable_pairing_mode(ctx: State<'_, AppContext>) -> String {
    ctx.pairing.enable_pairing_mode(DEFAULT_PAIRING_WINDOW_SECS)
}

#[tauri::command]
fn disable_pairing_mode(ctx: State<'_, AppContext>) {
    ctx.pairing.disable_pairing_mode();
}

#[tauri::command]
fn rotate_pairing_pin(ctx: State<'_, AppContext>) -> String {
    ctx.pairing.rotate_pin()
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn approve_pending_pair(
    ctx: State<'_, AppContext>,
    device_id: String,
    approved: bool,
    input: Option<bool>,
    clipboard: Option<bool>,
    files: Option<bool>,
    notifications: Option<bool>,
    files_mode: Option<FileConsentMode>,
    screen: Option<bool>,
    camera: Option<bool>,
    mic: Option<bool>,
    audio: Option<bool>,
    storage: Option<bool>,
    quick_actions: Option<bool>,
) -> bool {
    let perms = match (input, clipboard, files) {
        (Some(i), Some(c), Some(f)) => Some(PeerPermissions {
            input: i,
            clipboard: c,
            files: f,
            files_mode: files_mode.or(Some(if f {
                FileConsentMode::Ask
            } else {
                FileConsentMode::Deny
            })),
            notifications: notifications.unwrap_or(true),
            screen: screen.unwrap_or(false),
            camera: camera.unwrap_or(false),
            mic: mic.unwrap_or(false),
            audio: audio.unwrap_or(false),
            storage: storage.unwrap_or(false),
            quick_actions: quick_actions.unwrap_or(false),
        }),
        _ => None,
    };
    ctx.pairing.resolve_pending_pair(&device_id, approved, perms)
}

pub(crate) fn has_tv_connected_internal(app: &tauri::AppHandle) -> bool {
    let ctx = app.state::<AppContext>();
    has_connected_ws_peer(&ctx, "tv")
}

fn resolve_lan_ipv4() -> Result<String, String> {
    let ip = local_ip_address::local_ip()
        .map_err(|e| format!("Could not determine PC LAN IP address: {}", e))?;
    match ip {
        std::net::IpAddr::V4(v4) if !v4.is_loopback() && !v4.is_unspecified() => {
            Ok(v4.to_string())
        }
        other => Err(format!(
            "PC LAN IP is not a reachable IPv4 address: {}",
            other
        )),
    }
}

pub(crate) async fn ensure_tv_connected_internal(
    app: &tauri::AppHandle,
    auto_pair_if_unpaired: bool,
) -> Result<(), String> {
    let ctx = app.state::<AppContext>();
    if has_connected_ws_peer(&ctx, "tv") {
        // Bring Ecosystem to the foreground if the TV's background WebSocket is alive
        // while the user is on the Android TV launcher or another app (e.g. YouTube).
        if matches!(
            tokio::task::spawn_blocking(tv_adb_bridge::is_ecosystem_foreground_on_tv_blocking)
                .await,
            Ok(Some(false))
        ) {
            if tokio::task::spawn_blocking(tv_adb_bridge::launch_ecosystem_on_tv_blocking)
                .await
                .is_ok()
            {
                tokio::time::sleep(std::time::Duration::from_millis(350)).await;
            }
        }
        return Ok(());
    }
    let has_paired_tv = ctx
        .pairing
        .list_peers()
        .iter()
        .any(|p| p.device_type.eq_ignore_ascii_case("tv"));

    let launch_res = if has_paired_tv || !auto_pair_if_unpaired {
        tokio::task::spawn_blocking(tv_adb_bridge::launch_ecosystem_on_tv_blocking)
            .await
            .map_err(|e| format!("TV wake task failed: {}", e))?
    } else {
        let ip = resolve_lan_ipv4()?;
        let pin = ctx.pairing.enable_pairing_mode(DEFAULT_PAIRING_WINDOW_SECS);
        ctx.pairing.arm_one_shot_tv_auto_approve(&pin);
        tokio::task::spawn_blocking(move || {
            tv_adb_bridge::launch_ecosystem_pair_on_tv_blocking(&ip, WS_PORT, &pin)
        })
        .await
        .map_err(|e| format!("TV ADB pair task failed: {}", e))?
    };

    let serial = launch_res.map_err(|e| {
        format!(
            "Android TV is not connected to Ecosystem PC Hub and ADB auto-wake failed ({}). Open the Ecosystem app on your TV.",
            e
        )
    })?;

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(6000);
    while tokio::time::Instant::now() < deadline {
        if has_connected_ws_peer(&ctx, "tv") {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    }

    Err(format!(
        "Launched Ecosystem on Android TV ({}), but it did not connect to PC Hub within 6s. Click 'Pair Smart TV' in Ecosystem PC Hub.",
        serial
    ))
}

#[tauri::command]
async fn pair_smart_tv_adb(app: tauri::AppHandle) -> Result<String, String> {
    let ctx = app.state::<AppContext>();
    let ip = resolve_lan_ipv4()?;
    let pin = ctx.pairing.enable_pairing_mode(DEFAULT_PAIRING_WINDOW_SECS);
    ctx.pairing.arm_one_shot_tv_auto_approve(&pin);
    let serial = tokio::task::spawn_blocking(move || {
        tv_adb_bridge::launch_ecosystem_pair_on_tv_blocking(&ip, WS_PORT, &pin)
    })
    .await
    .map_err(|e| format!("TV ADB pair task failed: {}", e))??;

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(6500);
    while tokio::time::Instant::now() < deadline {
        if has_connected_ws_peer(&ctx, "tv") {
            return Ok("Smart TV paired and connected!".to_string());
        }
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    }

    Err(format!(
        "Sent pairing intent to TV ({}), but it did not connect within 6.5s. Make sure Ecosystem TV is updated and open.",
        serial
    ))
}

pub(crate) async fn cast_image_internal_async(
    app: &tauri::AppHandle,
    file_path: String,
) -> Result<String, String> {
    let path = PathBuf::from(&file_path);
    if !path.is_file() {
        return Err(format!("File does not exist: {}", file_path));
    }
    ensure_tv_connected_internal(app, true).await?;
    cast_image_internal(app, file_path)
}

pub(crate) fn cast_image_internal(app: &tauri::AppHandle, file_path: String) -> Result<String, String> {
    let ctx = app.state::<AppContext>();
    let path = PathBuf::from(&file_path);
    if !path.is_file() {
        return Err(format!("File does not exist: {}", file_path));
    }
    if !has_connected_ws_peer(&ctx, "tv") {
        return Err(
            "No Android TV connected to Ecosystem PC Hub. Open the Ecosystem app on your TV and ensure it is connected."
                .to_string(),
        );
    }
    let token = ctx.media_registry.register_cast(path.clone(), None, None);
    let ip = local_ip_address::local_ip()
        .map(|addr| addr.to_string())
        .unwrap_or_else(|_| "127.0.0.1".to_string());
    let stream_url = format!("http://{}:{}/media/{}", ip, MEDIA_PORT, token);
    let title = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_string());
    let envelope = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::CastIntent {
            url: stream_url.clone(),
            media_type: "image".to_string(),
            action: "play".to_string(),
            title,
            position_ms: Some(0),
            encrypted_token: Some(token),
            ws_port: Some(WS_PORT),
        },
    );
    let json = serde_json::to_string(&envelope).map_err(|e| e.to_string())?;
    ctx.outbound_tx
        .send(json)
        .map_err(|_| "No active WebSocket listener to deliver cast to TV.".to_string())?;
    Ok(stream_url)
}

pub(crate) fn cast_stop_internal(app: &tauri::AppHandle) -> Result<(), String> {
    let ctx = app.state::<AppContext>();
    let envelope = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::CastIntent {
            url: "ecosystem://stop".to_string(),
            media_type: "image".to_string(),
            action: "stop".to_string(),
            title: None,
            position_ms: None,
            encrypted_token: None,
            ws_port: Some(WS_PORT),
        },
    );
    let json = serde_json::to_string(&envelope).map_err(|e| e.to_string())?;
    let _ = ctx.outbound_tx.send(json);
    Ok(())
}

pub(crate) fn copy_image_internal(app: &tauri::AppHandle, file_path: String) -> Result<(), String> {
    let ctx = app.state::<AppContext>();
    let raw = std::fs::read(&file_path).map_err(|e| format!("Read image failed: {}", e))?;
    if !clipboard_watcher::apply_remote_image_bytes(
        &ctx.service_state.clipboard,
        &ctx.service_state.last_remote_clipboard,
        &raw,
    ) {
        return Err("Failed to copy image to OS clipboard".to_string());
    }
    // Also broadcast to connected peers if it fits in the encrypted clipboard frame
    if let Ok(dyn_img) = image::load_from_memory(&raw) {
        let rgba = dyn_img.to_rgba8();
        let (w, h) = rgba.dimensions();
        if let Some((mime, b64, hash)) =
            clipboard_watcher::encode_rgba_for_clipboard(w as usize, h as usize, rgba.as_raw())
        {
            ctx.service_state
                .clipboard_history
                .record(&mime, &b64, &hash, "pc");
            let env = WireEnvelope::new(
                ctx.device_id.clone(),
                EcosystemEvent::ClipboardSync {
                    mime_type: mime,
                    payload: b64,
                    content_hash: Some(hash),
                },
            );
            if let Ok(serialized) = serde_json::to_string(&env) {
                let _ = ctx.outbound_tx.send(serialized);
            }
        }
    }
    Ok(())
}

pub(crate) fn get_theme_json_internal(app: &tauri::AppHandle) -> String {
    let ctx = app.state::<AppContext>();
    match ctx.service_state.theme_state.lock().ok().and_then(|g| g.clone()) {
        Some(t) => serde_json::to_string(&t).unwrap_or_else(|_| "null".to_string()),
        None => "null".to_string(),
    }
}

#[cfg(unix)]
fn query_gallery_ipc(cmd: &str) -> Result<serde_json::Value, String> {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;

    let path = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .map(|d| d.join("ecosystem-gallery.sock"))
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join(".config/ecosystem-gallery/gallery.sock")
        });
    if !path.exists() {
        return Err("Ecosystem Gallery is not running".to_string());
    }
    let mut stream = UnixStream::connect(&path).map_err(|e| e.to_string())?;
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(1)));
    stream
        .write_all(format!("{}\n", cmd).as_bytes())
        .map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|e| e.to_string())?;
    serde_json::from_str(line.trim()).map_err(|e| e.to_string())
}

#[cfg(not(unix))]
fn query_gallery_ipc(_cmd: &str) -> Result<serde_json::Value, String> {
    Err("Gallery IPC is Linux-only".to_string())
}

#[tauri::command]
fn get_gallery_upload_status() -> serde_json::Value {
    match query_gallery_ipc("get_upload_status") {
        Ok(v) => v,
        Err(_) => serde_json::json!({ "running": false }),
    }
}

#[tauri::command]
fn set_gallery_upload_paused(paused: bool) -> Result<serde_json::Value, String> {
    query_gallery_ipc(if paused {
        "pause_upload"
    } else {
        "resume_upload"
    })
}

#[tauri::command]
fn resolve_transfer_prompt(
    ctx: State<'_, AppContext>,
    transfer_id: String,
    approved: bool,
) -> bool {
    ctx.transfers.resolve_consent(&transfer_id, approved)
}

#[tauri::command]
fn cancel_transfer(ctx: State<'_, AppContext>, transfer_id: String) -> bool {
    ctx.transfers.cancel_transfer(&transfer_id, true)
}

#[tauri::command]
fn clear_finished_transfers(ctx: State<'_, AppContext>) -> usize {
    ctx.transfers.clear_finished()
}

fn broadcast_trust_circle_sync(
    device_id: &str,
    trust_circle: &TrustCircleManager,
    outbound_tx: &broadcast::Sender<String>,
) {
    let payload = trust_circle.build_sync_payload();
    let certs: Vec<serde_json::Value> = payload
        .certificates
        .into_iter()
        .filter_map(|c| serde_json::to_value(c).ok())
        .collect();
    let env = WireEnvelope::new(
        device_id.to_string(),
        EcosystemEvent::TrustCircleSync {
            circle_id: payload.circle_id,
            circle_pubkey: payload.circle_pubkey,
            certificates: certs,
            crl_version: payload.crl_version,
            revoked_device_ids: payload.revoked_device_ids,
            crl_signature: payload.crl_signature,
        },
    );
    if let Ok(json) = serde_json::to_string(&env) {
        let _ = outbound_tx.send(json);
    }
}

#[tauri::command]
fn sync_theme(
    ctx: State<'_, AppContext>,
    seed: u32,
    mode: String,
    use_dynamic_color: Option<bool>,
    preset_id: Option<String>,
) -> Result<ThemeSyncState, String> {
    if !matches!(mode.as_str(), "light" | "dark" | "system") {
        return Err("Theme mode must be 'light', 'dark', or 'system'".to_string());
    }
    let next = ThemeSyncState {
        seed,
        mode: mode.clone(),
        use_dynamic_color,
        preset_id: preset_id.clone(),
        updated_at: crate::protocol::now_millis(),
        source_device_id: ctx.device_id.clone(),
    };
    ctx.service_state.set_theme_state(next.clone());
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::ThemeSync {
            seed,
            mode,
            use_dynamic_color,
            preset_id,
        },
    );
    if let Ok(json) = serde_json::to_string(&env) {
        let _ = ctx.outbound_tx.send(json);
    }
    Ok(next)
}

#[tauri::command]
fn sync_trust_circle(ctx: State<'_, AppContext>) -> TrustCircleStatus {
    for peer in ctx.pairing.list_peers() {
        let already = ctx
            .trust_circle
            .status()
            .members
            .iter()
            .any(|m| m.device_id == peer.device_id && m.device_pubkey == peer.public_key);
        if !already {
            ctx.trust_circle.issue_certificate(
                &peer.device_id,
                &peer.device_name,
                &peer.device_type,
                &peer.public_key,
            );
        }
    }
    broadcast_trust_circle_sync(&ctx.device_id, &ctx.trust_circle, &ctx.outbound_tx);
    ctx.trust_circle.status()
}

#[derive(Serialize)]
struct TrustCircleBackupResult {
    path: String,
    bundle_json: String,
    circle_id: String,
    crl_version: u64,
}

#[tauri::command]
fn export_trust_circle_backup(
    ctx: State<'_, AppContext>,
    passphrase: String,
) -> Result<TrustCircleBackupResult, String> {
    let bundle_json = ctx.trust_circle.export_encrypted_backup(&passphrase)?;
    let st = ctx.trust_circle.status();
    let safe_id: String = st
        .circle_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect();
    let filename = format!("trust-circle-backup-{}.eco-circle.json", safe_id);
    let dir = media_server::received_dir();
    let _ = std::fs::create_dir_all(&dir);
    let dest = dir.join(&filename);
    std::fs::write(&dest, &bundle_json).map_err(|e| format!("Failed to save backup: {}", e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(&dest) {
            let mut perms = meta.permissions();
            perms.set_mode(0o600);
            let _ = std::fs::set_permissions(&dest, perms);
        }
    }
    Ok(TrustCircleBackupResult {
        path: dest.to_string_lossy().to_string(),
        bundle_json,
        circle_id: st.circle_id,
        crl_version: st.crl_version,
    })
}

#[tauri::command]
fn import_trust_circle_backup(
    ctx: State<'_, AppContext>,
    backup_json: String,
    passphrase: String,
) -> Result<TrustCircleStatus, String> {
    let st = ctx.trust_circle.import_encrypted_backup(
        &backup_json,
        &passphrase,
        &ctx.device_id,
        &ctx.device_name,
        &ctx.pairing.public_key_b64(),
    )?;
    let sync_payload = ctx.trust_circle.build_sync_payload();
    for rev_id in &sync_payload.revoked_device_ids {
        ctx.pairing.revoke_peer(rev_id);
        ctx.sessions.revoke_device(rev_id);
        ctx.media_registry.revoke_for_device(rev_id);
        ctx.service_state.session_grants.revoke_for_device(rev_id);
    }
    broadcast_trust_circle_sync(&ctx.device_id, &ctx.trust_circle, &ctx.outbound_tx);
    Ok(st)
}

#[tauri::command]
fn revoke_peer(ctx: State<'_, AppContext>, device_id: String) -> bool {
    let removed = ctx.pairing.revoke_peer(&device_id);
    ctx.sessions.revoke_device(&device_id);
    ctx.media_registry.revoke_for_device(&device_id);
    ctx.service_state.session_grants.revoke_for_device(&device_id);
    let _ = ctx.trust_circle.revoke_member(&device_id);
    broadcast_trust_circle_sync(&ctx.device_id, &ctx.trust_circle, &ctx.outbound_tx);
    removed
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn update_peer_permissions(
    ctx: State<'_, AppContext>,
    device_id: String,
    input: bool,
    clipboard: bool,
    files: bool,
    notifications: Option<bool>,
    files_mode: Option<FileConsentMode>,
    screen: Option<bool>,
    camera: Option<bool>,
    mic: Option<bool>,
    audio: Option<bool>,
    storage: Option<bool>,
    quick_actions: Option<bool>,
) -> Option<PairedPeer> {
    let existing = ctx.pairing.peer_permissions(&device_id).unwrap_or_default();
    let mode = files_mode.unwrap_or(if files {
        FileConsentMode::Ask
    } else {
        FileConsentMode::Deny
    });
    ctx.pairing.update_peer_permissions(
        &device_id,
        PeerPermissions {
            input,
            clipboard,
            files: mode != FileConsentMode::Deny,
            files_mode: Some(mode),
            notifications: notifications.unwrap_or(existing.notifications),
            screen: screen.unwrap_or(existing.screen),
            camera: camera.unwrap_or(existing.camera),
            mic: mic.unwrap_or(existing.mic),
            audio: audio.unwrap_or(existing.audio),
            storage: storage.unwrap_or(existing.storage),
            quick_actions: quick_actions.unwrap_or(existing.quick_actions),
        },
    )
}

#[tauri::command]
fn apply_permission_preset(
    ctx: State<'_, AppContext>,
    device_id: String,
    preset: String,
) -> Result<PairedPeer, String> {
    let perms = PeerPermissions::from_preset(&preset)
        .ok_or_else(|| format!("Unknown permission preset: {}", preset))?;
    ctx.pairing
        .update_peer_permissions(&device_id, perms)
        .ok_or_else(|| "Peer device not found".to_string())
}

#[tauri::command]
fn clear_notifications(ctx: State<'_, AppContext>) {
    ctx.service_state.clear_notifications();
}

#[tauri::command]
fn reply_notification(
    ctx: State<'_, AppContext>,
    notification_id: String,
    reply_text: String,
) -> Result<(), String> {
    let trimmed = reply_text.trim().to_string();
    if trimmed.is_empty() {
        return Err("Reply text cannot be empty".to_string());
    }
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::NotificationAction {
            notification_id: notification_id.clone(),
            action: "reply".to_string(),
            reply_text: Some(trimmed),
        },
    );
    let json = serde_json::to_string(&env).map_err(|e| e.to_string())?;
    let _ = ctx.outbound_tx.send(json);
    ctx.service_state.remove_notification(&notification_id);
    Ok(())
}

#[tauri::command]
fn dismiss_notification(ctx: State<'_, AppContext>, notification_id: String) -> Result<(), String> {
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::NotificationAction {
            notification_id: notification_id.clone(),
            action: "dismiss".to_string(),
            reply_text: None,
        },
    );
    let json = serde_json::to_string(&env).map_err(|e| e.to_string())?;
    let _ = ctx.outbound_tx.send(json);
    ctx.service_state.remove_notification(&notification_id);
    Ok(())
}

#[tauri::command]
fn send_handoff_url(
    ctx: State<'_, AppContext>,
    url: String,
    title: Option<String>,
    position_ms: Option<u64>,
    target: Option<String>,
) -> Result<(), String> {
    let trimmed = url.trim().to_string();
    if !desktop_notify::is_safe_web_url(&trimmed) {
        return Err("Enter a valid http:// or https:// URL".to_string());
    }
    let final_url = desktop_notify::apply_handoff_timestamp(&trimmed, position_ms);
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::HandoffActivity {
            activity_type: "url".to_string(),
            url: Some(final_url),
            title,
            text: None,
            auto_open: target.as_deref() == Some("tv"),
            position_ms,
            target,
        },
    );
    let json = serde_json::to_string(&env).map_err(|e| e.to_string())?;
    let _ = ctx.outbound_tx.send(json);
    Ok(())
}

#[tauri::command]
fn handoff_current_media(ctx: State<'_, AppContext>, target: String) -> Result<String, String> {
    let media = mpris_bridge::query_current_media();
    let position_ms = media.as_ref().and_then(|m| m.position_ms);
    let title = media
        .as_ref()
        .map(|m| m.title.clone())
        .filter(|t| !t.trim().is_empty());

    let candidate_url = media
        .as_ref()
        .and_then(|m| m.url.clone())
        .filter(|u| desktop_notify::is_safe_web_url(u))
        .or_else(|| {
            let mut guard = ctx.service_state.clipboard.lock().ok()?;
            let cb_text = guard.as_mut()?.get_text().ok()?;
            let trimmed = cb_text.trim().to_string();
            if desktop_notify::is_safe_web_url(&trimmed) {
                Some(trimmed)
            } else {
                None
            }
        })
        .ok_or_else(|| "No active web media URL or clipboard link to hand off.".to_string())?;

    let final_url = desktop_notify::apply_handoff_timestamp(&candidate_url, position_ms);
    let target_norm = if target == "tv" { "tv" } else { "phone" }.to_string();
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::HandoffActivity {
            activity_type: "url".to_string(),
            url: Some(final_url.clone()),
            title,
            text: None,
            auto_open: target_norm == "tv",
            position_ms,
            target: Some(target_norm.clone()),
        },
    );
    let json = serde_json::to_string(&env).map_err(|e| e.to_string())?;
    let _ = ctx.outbound_tx.send(json);

    if target_norm == "tv" {
        let _ = tv_adb_bridge::open_url_on_tv(&final_url);
    }

    // Auto-pause PC source when handing off active playback
    if media.as_ref().map(|m| m.status.as_str()) == Some("playing") {
        let _ = mpris_bridge::handle_media_control("pause", None, None);
    }

    let suffix = position_ms
        .filter(|ms| *ms >= 1000)
        .map(|ms| format!(" at {}", desktop_notify::format_handoff_time(ms)))
        .unwrap_or_default();
    let dest = if target_norm == "tv" { "Smart TV" } else { "Pixel 9" };
    Ok(format!("Sent to {}{}", dest, suffix))
}

#[tauri::command]
fn handoff_tv_media_to_pc(ctx: State<'_, AppContext>) -> Result<String, String> {
    let tv_media = ctx
        .service_state
        .tv_media()
        .ok_or_else(|| "No active Smart TV media session.".to_string())?;
    let raw_url = tv_media
        .url
        .clone()
        .filter(|u| desktop_notify::is_safe_web_url(u))
        .ok_or_else(|| "Smart TV did not expose a resumable URL.".to_string())?;
    let pos_ms = tv_media.position_ms;
    let final_url = desktop_notify::apply_handoff_timestamp(&raw_url, pos_ms);
    desktop_notify::open_url_safe(&final_url)?;

    // Auto-pause Smart TV source
    let pause_env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::MediaControl {
            action: "pause".to_string(),
            volume: None,
            position_ms: None,
            target: Some("tv".to_string()),
        },
    );
    if let Ok(json) = serde_json::to_string(&pause_env) {
        let _ = ctx.outbound_tx.send(json);
    }
    let _ = tv_adb_bridge::control_tv_media(
        "pause",
        None,
        None,
        &ctx.service_state.adb_tx,
        &ctx.service_state.tv_media,
    );

    let suffix = pos_ms
        .filter(|ms| *ms >= 1000)
        .map(|ms| format!(" at {}", desktop_notify::format_handoff_time(ms)))
        .unwrap_or_default();
    Ok(format!("Opened on PC{}", suffix))
}

#[tauri::command]
fn open_handoff_url(url: String) -> Result<(), String> {
    desktop_notify::open_url_safe(&url)
}

#[tauri::command]
fn clear_handoffs(ctx: State<'_, AppContext>) {
    ctx.service_state.clear_handoffs();
}

#[tauri::command]
fn control_pc_media(
    action: String,
    volume: Option<f32>,
    position_ms: Option<u64>,
) -> Result<(), String> {
    mpris_bridge::handle_media_control(&action, volume, position_ms)
}

#[tauri::command]
fn control_tv_media(
    ctx: State<'_, AppContext>,
    action: String,
    volume: Option<f32>,
    position_ms: Option<u64>,
) -> Result<(), String> {
    // Prefer WebSocket for `seek` so the TV calls native MediaController.transportControls.seekTo().
    if action == "seek" && has_connected_ws_peer(&ctx, "tv") {
        let env = WireEnvelope::new(
            ctx.device_id.clone(),
            EcosystemEvent::MediaControl {
                action,
                volume,
                position_ms,
                target: Some("tv".to_string()),
            },
        );
        let json = serde_json::to_string(&env).map_err(|e| e.to_string())?;
        ctx.outbound_tx
            .send(json)
            .map_err(|e| format!("Failed to send TV media seek: {}", e))?;
        return Ok(());
    }
    if tv_adb_bridge::find_serial_for_target(DeviceTarget::Tv).is_some() {
        tv_adb_bridge::control_tv_media(
            &action,
            volume,
            position_ms,
            &ctx.service_state.adb_tx,
            &ctx.service_state.tv_media,
        )?;
        ctx.service_state.tv_media_refresh.notify_one();
        return Ok(());
    }
    if has_connected_ws_peer(&ctx, "tv") {
        let env = WireEnvelope::new(
            ctx.device_id.clone(),
            EcosystemEvent::MediaControl {
                action,
                volume,
                position_ms,
                target: Some("tv".to_string()),
            },
        );
        let json = serde_json::to_string(&env).map_err(|e| e.to_string())?;
        ctx.outbound_tx
            .send(json)
            .map_err(|e| format!("Failed to send TV media control: {}", e))?;
        return Ok(());
    }
    Err("Android TV is offline (neither ADB nor WebSocket peer connected)".to_string())
}

#[tauri::command]
fn control_phone_media(
    ctx: State<'_, AppContext>,
    action: String,
    volume: Option<f32>,
    position_ms: Option<u64>,
) -> Result<(), String> {
    if !has_connected_ws_peer(&ctx, "phone") {
        return Err("Phone is offline (not connected over WebSocket)".to_string());
    }
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::MediaControl {
            action,
            volume,
            position_ms,
            target: Some("phone".to_string()),
        },
    );
    let json = serde_json::to_string(&env).map_err(|e| e.to_string())?;
    let _ = ctx.outbound_tx.send(json);
    Ok(())
}

#[tauri::command]
async fn start_tv_voice_search(
    ctx: State<'_, AppContext>,
    mic_mode: Option<String>,
    language: Option<String>,
) -> Result<TvVoiceStatus, String> {
    Ok(ctx.service_state.tv_voice.start_session(
        ctx.device_id.clone(),
        mic_mode,
        language,
        "pc_hub",
        true,
        ctx.outbound_tx.clone(),
        ctx.service_state.adb_tx.clone(),
    ))
}

#[tauri::command]
fn stop_tv_voice_search(ctx: State<'_, AppContext>) -> TvVoiceStatus {
    ctx.service_state
        .tv_voice
        .stop_session(ctx.device_id.clone(), ctx.outbound_tx.clone())
}

#[tauri::command]
fn set_tv_voice_config(
    ctx: State<'_, AppContext>,
    mic_mode: Option<String>,
    auto_detect_tv: Option<bool>,
    language: Option<String>,
    pc_mic_consent: Option<bool>,
) -> TvVoiceStatus {
    ctx.service_state
        .tv_voice
        .set_config(mic_mode, auto_detect_tv, language, pc_mic_consent)
}

#[tauri::command]
async fn submit_tv_voice_query(
    ctx: State<'_, AppContext>,
    query: String,
    app_hint: Option<String>,
) -> Result<String, String> {
    ctx.service_state
        .tv_voice
        .submit_direct_query(&query, app_hint.as_deref(), "pc", &ctx.service_state.adb_tx)
        .await
}

#[tauri::command]
fn start_audio_sink(
    ctx: State<'_, AppContext>,
    target: Option<String>,
    target_device_id: Option<String>,
) -> Result<AudioSinkStatus, String> {
    let preferred_type = match target.as_deref() {
        Some("tv") => Some("tv"),
        _ => Some("phone"),
    };
    let peer_id = ctx
        .service_state
        .resolve_session_target(target_device_id.as_deref(), preferred_type)?;
    let status = ctx.service_state.audio.start(target.clone())?;
    ctx.service_state
        .session_grants
        .grant(SessionCapability::Audio, &peer_id);
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::AudioStreamControl {
            action: "start".to_string(),
            sample_rate: audio_bridge::AUDIO_SAMPLE_RATE,
            channels: audio_bridge::AUDIO_CHANNELS,
            encoding: "pcm_s16le".to_string(),
            target,
        },
    );
    if let Ok(json) = serde_json::to_string(&env) {
        let _ = ctx.outbound_tx.send(json);
    }
    Ok(status)
}

#[tauri::command]
fn stop_audio_sink(ctx: State<'_, AppContext>) -> AudioSinkStatus {
    ctx.service_state
        .session_grants
        .revoke(SessionCapability::Audio);
    ctx.service_state.audio.stop();
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::AudioStreamControl {
            action: "stop".to_string(),
            sample_rate: audio_bridge::AUDIO_SAMPLE_RATE,
            channels: audio_bridge::AUDIO_CHANNELS,
            encoding: "pcm_s16le".to_string(),
            target: None,
        },
    );
    if let Ok(json) = serde_json::to_string(&env) {
        let _ = ctx.outbound_tx.send(json);
    }
    ctx.service_state.audio.status()
}

#[tauri::command]
fn start_continuity_mic(
    ctx: State<'_, AppContext>,
    target_device_id: Option<String>,
) -> Result<MicStatus, String> {
    let peer_id = ctx
        .service_state
        .resolve_session_target(target_device_id.as_deref(), Some("phone"))?;
    ctx.service_state
        .session_grants
        .grant(SessionCapability::Mic, &peer_id);
    ctx.service_state.mic.mark_waiting_for_phone();
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::MicStreamControl {
            action: "start".to_string(),
            sample_rate: mic_bridge::MIC_SAMPLE_RATE,
            channels: mic_bridge::MIC_CHANNELS,
            encoding: "pcm_s16le".to_string(),
        },
    );
    if let Ok(json) = serde_json::to_string(&env) {
        let _ = ctx.outbound_tx.send(json);
    }
    Ok(ctx.service_state.mic.status())
}

#[tauri::command]
fn get_mic_status(ctx: State<'_, AppContext>) -> MicStatus {
    ctx.service_state.mic.status()
}

#[tauri::command]
fn set_mic_muted(ctx: State<'_, AppContext>, muted: bool) -> MicStatus {
    ctx.service_state.mic.set_muted(muted)
}

#[tauri::command]
fn stop_continuity_mic(ctx: State<'_, AppContext>) -> MicStatus {
    ctx.service_state
        .session_grants
        .revoke(SessionCapability::Mic);
    ctx.service_state.mic.end_incoming_stream();
    ctx.service_state.mic.mark_waiting_for_phone();
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::MicStreamControl {
            action: "stop".to_string(),
            sample_rate: mic_bridge::MIC_SAMPLE_RATE,
            channels: mic_bridge::MIC_CHANNELS,
            encoding: "pcm_s16le".to_string(),
        },
    );
    if let Ok(json) = serde_json::to_string(&env) {
        let _ = ctx.outbound_tx.send(json);
    }
    ctx.service_state.mic.status()
}

#[tauri::command]
fn start_continuity_camera(
    ctx: State<'_, AppContext>,
    facing: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    fps: Option<u32>,
    target_device_id: Option<String>,
) -> Result<CameraStatus, String> {
    let peer_id = ctx
        .service_state
        .resolve_session_target(target_device_id.as_deref(), Some("phone"))?;
    ctx.service_state
        .session_grants
        .grant(SessionCapability::Camera, &peer_id);
    let face = facing.unwrap_or_else(|| ctx.service_state.camera.current_facing());
    let w = width.unwrap_or(1280).clamp(640, 1920);
    let h = height.unwrap_or(720).clamp(480, 1080);
    let target_fps = fps.unwrap_or(30).clamp(10, 30);
    ctx.service_state.camera.set_facing(face.clone());
    ctx.service_state.camera.set_profile(w, h, target_fps);
    ctx.service_state.camera.mark_waiting_for_phone();
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::CameraStreamControl {
            action: "start".to_string(),
            width: w,
            height: h,
            fps: target_fps,
            facing: face,
            encoding: "mjpeg".to_string(),
        },
    );
    if let Ok(json) = serde_json::to_string(&env) {
        let _ = ctx.outbound_tx.send(json);
    }
    Ok(ctx.service_state.camera.status())
}

#[tauri::command]
fn get_webcam_status(ctx: State<'_, AppContext>) -> CameraStatus {
    ctx.service_state.camera.status()
}

#[tauri::command]
fn stop_continuity_camera(ctx: State<'_, AppContext>) -> CameraStatus {
    ctx.service_state
        .session_grants
        .revoke(SessionCapability::Camera);
    ctx.service_state.camera.end_incoming_stream();
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::CameraStreamControl {
            action: "stop".to_string(),
            width: 1280,
            height: 720,
            fps: 30,
            facing: ctx.service_state.camera.current_facing(),
            encoding: "mjpeg".to_string(),
        },
    );
    if let Ok(json) = serde_json::to_string(&env) {
        let _ = ctx.outbound_tx.send(json);
    }
    ctx.service_state.camera.status()
}

#[tauri::command]
fn switch_camera_lens(ctx: State<'_, AppContext>) -> CameraStatus {
    let next = if ctx.service_state.camera.current_facing() == "front" {
        "back".to_string()
    } else {
        "front".to_string()
    };
    ctx.service_state.camera.set_facing(next.clone());
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::CameraStreamControl {
            action: "switch_lens".to_string(),
            width: 1280,
            height: 720,
            fps: 30,
            facing: next,
            encoding: "mjpeg".to_string(),
        },
    );
    if let Ok(json) = serde_json::to_string(&env) {
        let _ = ctx.outbound_tx.send(json);
    }
    ctx.service_state.camera.status()
}

#[tauri::command]
fn get_camera_preview(ctx: State<'_, AppContext>) -> Option<String> {
    ctx.service_state.camera.latest_preview_data_url()
}

#[tauri::command]
fn open_webcam_test_preview(ctx: State<'_, AppContext>) -> Result<String, String> {
    ctx.service_state.camera.launch_test_preview()
}

#[tauri::command]
fn close_webcam_test_preview(ctx: State<'_, AppContext>) -> CameraStatus {
    ctx.service_state.camera.close_test_preview();
    ctx.service_state.camera.status()
}

#[tauri::command]
fn start_display_stream(
    ctx: State<'_, AppContext>,
    fps: Option<u32>,
    quality: Option<u32>,
    target_device_id: Option<String>,
) -> Result<DisplayStreamStatus, String> {
    let peer_id = ctx
        .service_state
        .resolve_session_target(target_device_id.as_deref(), Some("phone"))?;
    let f = fps.unwrap_or(8);
    let q = quality.unwrap_or(72);
    let status = ctx.service_state.screen.start(f, q);
    if status.active {
        ctx.service_state
            .session_grants
            .grant(SessionCapability::Screen, &peer_id);
        let env = WireEnvelope::new(
            ctx.device_id.clone(),
            EcosystemEvent::DisplayStreamControl {
                action: "start".to_string(),
                fps: f,
                quality: q,
                codec: Some("mjpeg".to_string()),
            },
        );
        if let Ok(json) = serde_json::to_string(&env) {
            let _ = ctx.outbound_tx.send(json);
        }
    }
    Ok(status)
}

#[tauri::command]
fn stop_display_stream(ctx: State<'_, AppContext>) -> DisplayStreamStatus {
    ctx.service_state
        .session_grants
        .revoke(SessionCapability::Screen);
    ctx.service_state.screen.stop();
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::DisplayStreamControl {
            action: "stop".to_string(),
            fps: 30,
            quality: 75,
            codec: None,
        },
    );
    if let Ok(json) = serde_json::to_string(&env) {
        let _ = ctx.outbound_tx.send(json);
    }
    ctx.service_state.screen.status()
}

#[tauri::command]
fn set_universal_control(
    ctx: State<'_, AppContext>,
    active: bool,
    target: Option<String>,
    edge: Option<String>,
) -> UniversalControlInfo {
    let info = ctx
        .service_state
        .universal_control
        .set_state(active, target, edge);
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::UniversalControlState {
            active: info.active,
            edge: Some(info.edge.clone()),
            target: Some(info.target.clone()),
            cursor_x: Some(info.cursor_x),
            cursor_y: Some(info.cursor_y),
        },
    );
    if let Ok(json) = serde_json::to_string(&env) {
        let _ = ctx.outbound_tx.send(json);
    }
    info
}

#[tauri::command]
fn universal_control_move(
    ctx: State<'_, AppContext>,
    dx: f32,
    dy: f32,
    width: u32,
    height: u32,
) -> UniversalControlInfo {
    let (nx, ny, _, _) = ctx
        .service_state
        .universal_control
        .move_delta(dx, dy, width, height);
    let info = ctx.service_state.universal_control.status();
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::UniversalControlState {
            active: info.active,
            edge: Some(info.edge.clone()),
            target: Some(info.target.clone()),
            cursor_x: Some(nx),
            cursor_y: Some(ny),
        },
    );
    if let Ok(json) = serde_json::to_string(&env) {
        let _ = ctx.outbound_tx.send(json);
    }
    info
}

#[tauri::command]
fn universal_control_set_pos(ctx: State<'_, AppContext>, x: f32, y: f32) -> UniversalControlInfo {
    let (nx, ny) = ctx.service_state.universal_control.set_pos(x, y);
    let info = ctx.service_state.universal_control.status();
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::UniversalControlState {
            active: info.active,
            edge: Some(info.edge.clone()),
            target: Some(info.target.clone()),
            cursor_x: Some(nx),
            cursor_y: Some(ny),
        },
    );
    if let Ok(json) = serde_json::to_string(&env) {
        let _ = ctx.outbound_tx.send(json);
    }
    info
}

fn has_connected_ws_peer(ctx: &AppContext, target: &str) -> bool {
    let active_ids: Vec<String> = ctx
        .service_state
        .connected_peers
        .lock()
        .map(|m| {
            m.iter()
                .filter(|(_, count)| **count > 0)
                .map(|(id, _)| id.clone())
                .collect()
        })
        .unwrap_or_default();
    if active_ids.is_empty() {
        return false;
    }
    let peers = ctx.service_state.pairing.list_peers();
    active_ids.iter().any(|id| {
        if let Some(p) = peers.iter().find(|p| p.device_id == *id) {
            p.device_type.eq_ignore_ascii_case(target)
        } else if target.eq_ignore_ascii_case("phone") {
            id.starts_with("phone-") || id.starts_with("mobile-")
        } else if target.eq_ignore_ascii_case("tv") {
            id.starts_with("tv-")
        } else {
            false
        }
    })
}

fn dispatch_device_command_or_ws(
    ctx: &AppContext,
    dev: DeviceTarget,
    cmd: DeviceCommand,
    ws_event: Option<EcosystemEvent>,
) -> Result<(), String> {
    if tv_adb_bridge::find_serial_for_target(dev).is_some() {
        ctx.service_state
            .adb_tx
            .send(cmd)
            .map_err(|e| format!("ADB command queue error: {}", e))?;
        return Ok(());
    }
    if let Some(ev) = ws_event {
        if has_connected_ws_peer(ctx, dev.as_str()) {
            let env = WireEnvelope::new(ctx.device_id.clone(), ev);
            let json = serde_json::to_string(&env).map_err(|e| e.to_string())?;
            ctx.outbound_tx
                .send(json)
                .map_err(|e| format!("WebSocket broadcast error: {}", e))?;
            return Ok(());
        }
    }
    let label = if dev == DeviceTarget::Phone {
        "Phone"
    } else {
        "Android TV"
    };
    Err(format!(
        "{} is offline (neither ADB nor WebSocket peer connected)",
        label
    ))
}

#[tauri::command]
fn universal_control_click(ctx: State<'_, AppContext>, width: u32, height: u32) {
    let info = ctx.service_state.universal_control.status();
    let dev = DeviceTarget::from_str(&info.target);
    let px = (info.cursor_x * width.max(1) as f32).round() as i32;
    let py = (info.cursor_y * height.max(1) as f32).round() as i32;
    let _ = dispatch_device_command_or_ws(
        &ctx,
        dev,
        DeviceCommand::Tap {
            target: dev,
            x: px,
            y: py,
        },
        Some(EcosystemEvent::RemotePointer {
            action: "tap".to_string(),
            target: info.target.clone(),
            x: Some(info.cursor_x),
            y: Some(info.cursor_y),
            x2: None,
            y2: None,
            duration_ms: None,
            key: None,
            text: None,
        }),
    );
}

#[tauri::command]
fn universal_control_swipe(
    ctx: State<'_, AppContext>,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    duration_ms: Option<u32>,
    width: u32,
    height: u32,
) {
    let info = ctx.service_state.universal_control.status();
    let dur = duration_ms.unwrap_or(220).clamp(50, 2000);
    let dev = DeviceTarget::from_str(&info.target);
    let w = width.max(1) as f32;
    let h = height.max(1) as f32;
    let _ = dispatch_device_command_or_ws(
        &ctx,
        dev,
        DeviceCommand::Swipe {
            target: dev,
            x1: (x1.clamp(0.0, 1.0) * w).round() as i32,
            y1: (y1.clamp(0.0, 1.0) * h).round() as i32,
            x2: (x2.clamp(0.0, 1.0) * w).round() as i32,
            y2: (y2.clamp(0.0, 1.0) * h).round() as i32,
            duration_ms: dur,
        },
        Some(EcosystemEvent::RemotePointer {
            action: "swipe".to_string(),
            target: info.target.clone(),
            x: Some(x1.clamp(0.0, 1.0)),
            y: Some(y1.clamp(0.0, 1.0)),
            x2: Some(x2.clamp(0.0, 1.0)),
            y2: Some(y2.clamp(0.0, 1.0)),
            duration_ms: Some(dur),
            key: None,
            text: None,
        }),
    );
}

#[tauri::command]
fn list_adb_targets() -> Vec<AdbDeviceInfo> {
    tv_adb_bridge::list_connected_adb_devices()
}

#[tauri::command]
fn list_desk_apps(
    ctx: State<'_, AppContext>,
    include_icons: Option<bool>,
    limit: Option<u32>,
) -> Vec<crate::desk_companion::DeskAppEntry> {
    ctx.service_state
        .desk_companion
        .enumerate_apps(include_icons.unwrap_or(true), limit.unwrap_or(80) as usize)
}

#[tauri::command]
fn launch_desk_app(ctx: State<'_, AppContext>, desktop_id: String) -> Result<(), String> {
    ctx.service_state.desk_companion.launch_app(&desktop_id)
}

#[tauri::command]
fn desk_capture_action(
    ctx: State<'_, AppContext>,
    action: String,
    mode: Option<String>,
    copy_to_clipboard: Option<bool>,
) -> crate::desk_companion::DeskCaptureResultPayload {
    ctx.service_state.desk_companion.handle_capture(
        &action,
        mode.as_deref().unwrap_or("fullscreen"),
        copy_to_clipboard.unwrap_or(true),
        &ctx.service_state.paste_ctx,
    )
}

#[tauri::command]
fn get_desk_capture_status(
    ctx: State<'_, AppContext>,
) -> crate::desk_companion::DeskCaptureResultPayload {
    let (recording, path) = ctx.service_state.desk_companion.is_recording();
    crate::desk_companion::DeskCaptureResultPayload {
        action: "record_status".to_string(),
        ok: true,
        recording,
        saved_path: path,
        message: None,
    }
}

#[tauri::command]
fn send_device_key(
    ctx: State<'_, AppContext>,
    target: String,
    key: String,
    long_press: Option<bool>,
) -> Result<(), String> {
    let dev = DeviceTarget::from_str(&target);
    let clean_target = dev.as_str().to_string();
    let is_long_press = long_press.unwrap_or(false);
    if key == "Notifications" {
        return dispatch_device_command_or_ws(
            &ctx,
            dev,
            DeviceCommand::ExpandNotifications { target: dev },
            Some(EcosystemEvent::RemotePointer {
                action: "key".to_string(),
                target: clean_target,
                x: None,
                y: None,
                x2: None,
                y2: None,
                duration_ms: None,
                key: Some(key),
                text: None,
            }),
        );
    }
    let code = tv_adb_bridge::tv_key_to_android_keycode(&key)
        .ok_or_else(|| format!("Unknown remote key: {}", key))?;
    let cmd = if is_long_press {
        DeviceCommand::LongPressKeyCode { target: dev, code }
    } else {
        DeviceCommand::KeyCode { target: dev, code }
    };
    let ws_event = if is_long_press {
        EcosystemEvent::KeyAction {
            key: key.clone(),
            long_press: true,
            target: Some(clean_target),
        }
    } else {
        EcosystemEvent::RemotePointer {
            action: "key".to_string(),
            target: clean_target,
            x: None,
            y: None,
            x2: None,
            y2: None,
            duration_ms: None,
            key: Some(key.clone()),
            text: None,
        }
    };
    dispatch_device_command_or_ws(&ctx, dev, cmd, Some(ws_event))?;
    if dev == DeviceTarget::Tv && (key.starts_with("Volume") || key.starts_with("Media")) {
        ctx.service_state.tv_media_refresh.notify_one();
    }
    Ok(())
}

#[tauri::command]
fn send_device_text(
    ctx: State<'_, AppContext>,
    target: String,
    text: String,
) -> Result<(), String> {
    let dev = DeviceTarget::from_str(&target);
    let clean_target = dev.as_str().to_string();
    dispatch_device_command_or_ws(
        &ctx,
        dev,
        DeviceCommand::Text {
            target: dev,
            text: text.clone(),
        },
        Some(EcosystemEvent::RemotePointer {
            action: "text".to_string(),
            target: clean_target,
            x: None,
            y: None,
            x2: None,
            y2: None,
            duration_ms: None,
            key: None,
            text: Some(text),
        }),
    )
}

#[tauri::command]
fn send_device_tap(
    ctx: State<'_, AppContext>,
    target: String,
    x: i32,
    y: i32,
) -> Result<(), String> {
    let dev = DeviceTarget::from_str(&target);
    let clean_target = dev.as_str().to_string();
    let (w, h) = if dev == DeviceTarget::Tv {
        (1920.0_f32, 1080.0_f32)
    } else {
        (1008.0_f32, 2244.0_f32)
    };
    dispatch_device_command_or_ws(
        &ctx,
        dev,
        DeviceCommand::Tap { target: dev, x, y },
        Some(EcosystemEvent::RemotePointer {
            action: "tap".to_string(),
            target: clean_target,
            x: Some((x as f32 / w).clamp(0.0, 1.0)),
            y: Some((y as f32 / h).clamp(0.0, 1.0)),
            x2: None,
            y2: None,
            duration_ms: None,
            key: None,
            text: None,
        }),
    )
}

fn dispatch_device_mouse(
    ctx: &AppContext,
    dev: DeviceTarget,
    cmd: DeviceCommand,
    event: EcosystemEvent,
) {
    if tv_adb_bridge::find_serial_for_target(dev).is_some() {
        let _ = ctx.service_state.adb_tx.send(cmd);
    } else {
        let env = WireEnvelope::new(ctx.device_id.clone(), event);
        if let Ok(json) = serde_json::to_string(&env) {
            let _ = ctx.outbound_tx.send(json);
        }
    }
}

#[tauri::command]
fn send_device_mouse_move(ctx: State<'_, AppContext>, target: String, dx: f32, dy: f32) {
    let dev = DeviceTarget::from_str(&target);
    dispatch_device_mouse(
        &ctx,
        dev,
        DeviceCommand::MouseMove {
            target: dev,
            dx,
            dy,
        },
        EcosystemEvent::MouseMove {
            dx,
            dy,
            target: Some(target),
        },
    );
}

#[tauri::command]
fn send_device_mouse_click(
    ctx: State<'_, AppContext>,
    target: String,
    button: String,
    state: String,
) {
    let dev = DeviceTarget::from_str(&target);
    dispatch_device_mouse(
        &ctx,
        dev,
        DeviceCommand::MouseClick {
            target: dev,
            button: button.clone(),
            state: state.clone(),
        },
        EcosystemEvent::MouseClick {
            button,
            state,
            target: Some(target),
        },
    );
}

#[tauri::command]
fn send_device_mouse_scroll(ctx: State<'_, AppContext>, target: String, dx: f32, dy: f32) {
    let dev = DeviceTarget::from_str(&target);
    dispatch_device_mouse(
        &ctx,
        dev,
        DeviceCommand::MouseScroll {
            target: dev,
            dx,
            dy,
        },
        EcosystemEvent::MouseScroll {
            dx,
            dy,
            target: Some(target),
        },
    );
}

#[tauri::command]
fn hide_device_mouse(ctx: State<'_, AppContext>, target: String) {
    let dev = DeviceTarget::from_str(&target);
    dispatch_device_mouse(
        &ctx,
        dev,
        DeviceCommand::MouseHide { target: dev },
        EcosystemEvent::RemotePointer {
            action: "mouse_hide".to_string(),
            target,
            x: None,
            y: None,
            x2: None,
            y2: None,
            duration_ms: None,
            key: None,
            text: None,
        },
    );
}

#[tauri::command]
fn send_device_swipe(
    ctx: State<'_, AppContext>,
    target: String,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    duration_ms: u32,
) -> Result<(), String> {
    let dev = DeviceTarget::from_str(&target);
    let clean_target = dev.as_str().to_string();
    let (w, h) = if dev == DeviceTarget::Tv {
        (1920.0_f32, 1080.0_f32)
    } else {
        (1008.0_f32, 2244.0_f32)
    };
    dispatch_device_command_or_ws(
        &ctx,
        dev,
        DeviceCommand::Swipe {
            target: dev,
            x1,
            y1,
            x2,
            y2,
            duration_ms,
        },
        Some(EcosystemEvent::RemotePointer {
            action: "swipe".to_string(),
            target: clean_target,
            x: Some((x1 as f32 / w).clamp(0.0, 1.0)),
            y: Some((y1 as f32 / h).clamp(0.0, 1.0)),
            x2: Some((x2 as f32 / w).clamp(0.0, 1.0)),
            y2: Some((y2 as f32 / h).clamp(0.0, 1.0)),
            duration_ms: Some(duration_ms.clamp(10, 5000)),
            key: None,
            text: None,
        }),
    )
}

#[tauri::command]
fn launch_device_app(
    ctx: State<'_, AppContext>,
    target: String,
    package_name: String,
) -> Result<(), String> {
    let dev = DeviceTarget::from_str(&target);
    let clean_target = dev.as_str().to_string();
    dispatch_device_command_or_ws(
        &ctx,
        dev,
        DeviceCommand::LaunchApp {
            target: dev,
            package_name: package_name.clone(),
        },
        Some(EcosystemEvent::LaunchApp {
            package_name,
            app_name: None,
            target: Some(clean_target),
        }),
    )
}

#[tauri::command]
fn open_live_mirror(target: String) -> Result<String, String> {
    tv_adb_bridge::launch_scrcpy_mirror(DeviceTarget::from_str(&target))
}

#[tauri::command]
async fn capture_device_screen(target: String) -> Result<String, String> {
    let dev = DeviceTarget::from_str(&target);
    tauri::async_runtime::spawn_blocking(move || tv_adb_bridge::capture_screen_data_url(dev))
        .await
        .map_err(|e| format!("Screen capture task error: {}", e))?
}

fn parse_dialog_stdout(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(target_os = "linux")]
async fn pick_file_linux_fallback() -> Result<Option<String>, String> {
    // 1. KDE native kdialog (if installed)
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    if let Ok(out) = tokio::task::spawn_blocking(move || {
        std::process::Command::new("kdialog")
            .args(["--getopenfilename", &home, "--title", "Select File to Send or Cast"])
            .output()
    })
    .await
    {
        if let Ok(output) = out {
            if output.status.success() {
                return Ok(parse_dialog_stdout(&String::from_utf8_lossy(&output.stdout)));
            }
            if output.status.code() == Some(1) {
                return Ok(None); // User cancelled
            }
        }
    }

    // 2. GTK zenity (if installed)
    if let Ok(out) = tokio::task::spawn_blocking(|| {
        std::process::Command::new("zenity")
            .args(["--file-selection", "--title=Select File to Send or Cast"])
            .output()
    })
    .await
    {
        if let Ok(output) = out {
            if output.status.success() {
                return Ok(parse_dialog_stdout(&String::from_utf8_lossy(&output.stdout)));
            }
            if output.status.code() == Some(1) {
                return Ok(None); // User cancelled
            }
        }
    }

    // 3. XDG Desktop Portal via ashpd (3s timeout on .send() so a broken portal never hangs)
    let req = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        ashpd::desktop::file_chooser::SelectedFiles::open_file()
            .title("Select File to Send or Cast")
            .send(),
    )
    .await
    .map_err(|_| {
        "Could not open file picker: XDG Desktop Portal timed out. Restart plasma-xdg-desktop-portal-kde or install kdialog/zenity.".to_string()
    })?
    .map_err(|e| format!("Could not open file picker (portal error): {}", e))?;

    match req.response() {
        Ok(response) => {
            let first = response.uris().first().and_then(|uri| {
                uri.to_file_path()
                    .ok()
                    .map(|p| p.to_string_lossy().to_string())
            });
            Ok(first)
        }
        Err(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)) => Ok(None),
        Err(e) => Err(format!("File dialog error: {}", e)),
    }
}

#[tauri::command]
async fn pick_local_file(app: tauri::AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::{DialogExt, FilePath};

    let (tx, rx) = tokio::sync::oneshot::channel::<Option<FilePath>>();
    app.dialog()
        .file()
        .set_title("Select File to Send or Cast")
        .pick_file(move |fp| {
            let _ = tx.send(fp);
        });

    match rx.await {
        Ok(Some(FilePath::Path(p))) => Ok(Some(p.to_string_lossy().to_string())),
        Ok(Some(FilePath::Url(u))) => Ok(u
            .to_file_path()
            .ok()
            .map(|p| p.to_string_lossy().to_string())
            .or_else(|| Some(u.to_string()))),
        Ok(None) => Ok(None),
        Err(_) => {
            #[cfg(target_os = "linux")]
            {
                return pick_file_linux_fallback().await;
            }
            #[cfg(not(target_os = "linux"))]
            {
                Err("Could not open native file picker dialog.".to_string())
            }
        }
    }
}

#[tauri::command]
async fn send_file_to_device(
    ctx: State<'_, AppContext>,
    target: String,
    file_path: String,
) -> Result<String, String> {
    let dev = DeviceTarget::from_str(&target);
    let preferred_type = match dev {
        DeviceTarget::Phone => "phone",
        DeviceTarget::Tv => "tv",
    };

    // Prefer encrypted `:8900` files.v2 download offer when a paired peer of this type exists
    // (especially for Phone, where ADB may not be attached on Windows or second phones).
    if let Ok(peer_id) = ctx
        .service_state
        .resolve_session_target(None, Some(preferred_type))
    {
        if dev == DeviceTarget::Phone {
            let path = PathBuf::from(&file_path);
            let (transfer_id, name, size) = ctx
                .service_state
                .transfers
                .register_outgoing_file(&peer_id, path)?;
            let env = WireEnvelope::new(
                ctx.device_id.clone(),
                EcosystemEvent::TransferOffer {
                    transfer_id,
                    name: name.clone(),
                    size,
                    chunk_size: crate::transfer::DEFAULT_CHUNK_SIZE,
                    direction: "download".to_string(),
                },
            );
            let json = serde_json::to_string(&env).map_err(|e| e.to_string())?;
            let _ = ctx.outbound_tx.send(json);
            return Ok(format!(
                "Offering \"{}\" ({} bytes) to Phone over encrypted link…",
                name, size
            ));
        }
    }

    let path_for_adb = file_path.clone();
    match tauri::async_runtime::spawn_blocking(move || {
        tv_adb_bridge::push_file_to_device(dev, &path_for_adb)
    })
    .await
    .map_err(|e| format!("File send task error: {}", e))?
    {
        Ok(msg) => Ok(msg),
        Err(adb_err) => {
            // If ADB fails for TV and a paired TV peer exists on `:8900`, offer over encrypted link.
            if let Ok(peer_id) = ctx
                .service_state
                .resolve_session_target(None, Some(preferred_type))
            {
                let path = PathBuf::from(&file_path);
                let (transfer_id, name, size) = ctx
                    .service_state
                    .transfers
                    .register_outgoing_file(&peer_id, path)?;
                let env = WireEnvelope::new(
                    ctx.device_id.clone(),
                    EcosystemEvent::TransferOffer {
                        transfer_id,
                        name: name.clone(),
                        size,
                        chunk_size: crate::transfer::DEFAULT_CHUNK_SIZE,
                        direction: "download".to_string(),
                    },
                );
                let json = serde_json::to_string(&env).map_err(|e| e.to_string())?;
                let _ = ctx.outbound_tx.send(json);
                return Ok(format!(
                    "Offering \"{}\" ({} bytes) over encrypted link…",
                    name, size
                ));
            }
            Err(adb_err)
        }
    }
}

#[tauri::command]
fn list_received_files() -> Vec<SharedFileEntry> {
    media_server::list_received_files()
}

#[tauri::command]
fn get_autostart_enabled(app: tauri::AppHandle) -> bool {
    app.autolaunch().is_enabled().unwrap_or(false)
}

#[tauri::command]
fn set_autostart_enabled(app: tauri::AppHandle, enabled: bool) -> Result<bool, String> {
    let autolaunch = app.autolaunch();
    if enabled {
        autolaunch.enable().map_err(|e| e.to_string())?;
    } else if autolaunch.is_enabled().unwrap_or(false) {
        autolaunch.disable().map_err(|e| e.to_string())?;
    }
    autolaunch.is_enabled().map_err(|e| e.to_string())
}

#[tauri::command]
fn ring_device(
    ctx: State<'_, AppContext>,
    target: String,
    action: Option<String>,
) -> Result<(), String> {
    let act = action.unwrap_or_else(|| "ring".to_string());
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::FindDevice {
            action: act,
            target,
            message: Some(format!("Find My Device from {}", ctx.device_name)),
        },
    );
    let json = serde_json::to_string(&env).map_err(|e| e.to_string())?;
    let _ = ctx.outbound_tx.send(json);
    Ok(())
}

#[tauri::command]
fn request_phone_capture(
    ctx: State<'_, AppContext>,
    mode: Option<String>,
    facing: Option<String>,
    target_device_id: Option<String>,
) -> Result<(), String> {
    let peer_id = ctx
        .service_state
        .resolve_session_target(target_device_id.as_deref(), Some("phone"))?;
    ctx.service_state
        .session_grants
        .grant(SessionCapability::Camera, &peer_id);
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::CameraCapture {
            action: "request".to_string(),
            mode: mode.unwrap_or_else(|| "photo".to_string()),
            facing: Some(facing.unwrap_or_else(|| "back".to_string())),
            image_b64: None,
            filename: None,
        },
    );
    let json = serde_json::to_string(&env).map_err(|e| e.to_string())?;
    let _ = ctx.outbound_tx.send(json);
    Ok(())
}

#[tauri::command]
fn send_device_quick_action(
    ctx: State<'_, AppContext>,
    target: String,
    action: String,
) -> Result<(), String> {
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::DeviceQuickAction { action, target },
    );
    let json = serde_json::to_string(&env).map_err(|e| e.to_string())?;
    let _ = ctx.outbound_tx.send(json);
    Ok(())
}

#[tauri::command]
fn request_phone_storage_list(
    ctx: State<'_, AppContext>,
    folder: String,
    limit: Option<u32>,
    target_device_id: Option<String>,
) -> Result<String, String> {
    let peer_id = ctx
        .service_state
        .resolve_session_target(target_device_id.as_deref(), Some("phone"))?;
    ctx.service_state
        .session_grants
        .grant(SessionCapability::Storage, &peer_id);
    let req_id = uuid::Uuid::new_v4().to_string();
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::StorageListRequest {
            request_id: req_id.clone(),
            action: "list".to_string(),
            folder,
            rel_path: None,
            limit: Some(limit.unwrap_or(40).clamp(1, 100)),
        },
    );
    let json = serde_json::to_string(&env).map_err(|e| e.to_string())?;
    let _ = ctx.outbound_tx.send(json);
    Ok(req_id)
}

#[tauri::command]
fn pull_phone_storage_file(
    ctx: State<'_, AppContext>,
    folder: String,
    rel_path: String,
    target_device_id: Option<String>,
) -> Result<String, String> {
    let peer_id = ctx
        .service_state
        .resolve_session_target(target_device_id.as_deref(), Some("phone"))?;
    ctx.service_state
        .session_grants
        .grant(SessionCapability::Storage, &peer_id);
    let req_id = uuid::Uuid::new_v4().to_string();
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::StorageListRequest {
            request_id: req_id.clone(),
            action: "pull".to_string(),
            folder,
            rel_path: Some(rel_path),
            limit: None,
        },
    );
    let json = serde_json::to_string(&env).map_err(|e| e.to_string())?;
    let _ = ctx.outbound_tx.send(json);
    Ok(req_id)
}

#[derive(Serialize)]
struct UpdateCheckResult {
    current_version: String,
    latest_version: String,
    update_available: bool,
    release_url: String,
}

#[tauri::command]
async fn check_for_updates() -> Result<UpdateCheckResult, String> {
    let current = env!("CARGO_PKG_VERSION").to_string();
    tauri::async_runtime::spawn_blocking(move || {
        let out = std::process::Command::new("curl")
            .args([
                "-fsSL",
                "--max-time",
                "6",
                "-H",
                "Accept: application/vnd.github+json",
                "https://api.github.com/repos/moughitlasfar1/ecosystem/releases/latest",
            ])
            .output()
            .map_err(|e| format!("Update check failed: {}", e))?;
        if !out.status.success() {
            return Err("Could not reach GitHub Releases".to_string());
        }
        let body: serde_json::Value =
            serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
        let tag = body
            .get("tag_name")
            .and_then(|v| v.as_str())
            .unwrap_or(&current)
            .trim_start_matches('v')
            .to_string();
        let html_url = body
            .get("html_url")
            .and_then(|v| v.as_str())
            .unwrap_or("https://github.com/moughitlasfar1/ecosystem/releases")
            .to_string();
        let parse_semver = |s: &str| -> (u32, u32, u32) {
            let mut parts = s.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
            (
                parts.next().unwrap_or(0),
                parts.next().unwrap_or(0),
                parts.next().unwrap_or(0),
            )
        };
        let update_available = parse_semver(&tag) > parse_semver(&current);
        Ok(UpdateCheckResult {
            current_version: current,
            latest_version: tag,
            update_available,
            release_url: html_url,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn run_ecosystem_doctor(ctx: State<'_, AppContext>) -> Result<doctor::DoctorReport, String> {
    let keyring = ctx.pairing.keyring_backend();
    let display = ctx.service_state.display_backend.clone();
    let paired_count = ctx.pairing.list_peers().len();
    tauri::async_runtime::spawn_blocking(move || {
        doctor::run_diagnostics(&keyring, &display, paired_count)
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn toggle_pin_clipboard_item(ctx: State<'_, AppContext>, id: String) -> bool {
    ctx.service_state.clipboard_history.toggle_pin(&id)
}

#[tauri::command]
fn apply_clipboard_history_item(
    ctx: State<'_, AppContext>,
    id: String,
    resend: bool,
) -> Result<(), String> {
    let (mime_type, payload, content_hash) = ctx
        .service_state
        .clipboard_history
        .get(&id)
        .ok_or_else(|| "Clipboard history entry not found".to_string())?;
    clipboard_watcher::apply_remote_clipboard(
        &ctx.service_state.clipboard,
        &ctx.service_state.last_remote_clipboard,
        &mime_type,
        &payload,
        Some(&content_hash),
    );
    if resend {
        let env = WireEnvelope::new(
            ctx.device_id.clone(),
            EcosystemEvent::ClipboardSync {
                mime_type,
                payload,
                content_hash: Some(content_hash),
            },
        );
        let json = serde_json::to_string(&env).map_err(|e| e.to_string())?;
        let _ = ctx.outbound_tx.send(json);
    }
    Ok(())
}

#[tauri::command]
fn clear_unpinned_clipboard_history(ctx: State<'_, AppContext>) {
    ctx.service_state.clipboard_history.clear_unpinned();
}

#[tauri::command]
fn cast_clipboard_url(ctx: State<'_, AppContext>) -> Result<String, String> {
    let clipboard_text = {
        let mut guard = ctx
            .service_state
            .clipboard
            .lock()
            .map_err(|_| "Clipboard unavailable".to_string())?;
        let Some(ref mut cb) = *guard else {
            return Err("OS clipboard handle unavailable".to_string());
        };
        cb.get_text().unwrap_or_default()
    };
    let trimmed = clipboard_text.trim().to_string();
    if !desktop_notify::is_safe_web_url(&trimmed) {
        return Err("Copy an http:// or https:// link to your clipboard first.".to_string());
    }

    let handoff = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::HandoffActivity {
            activity_type: "url".to_string(),
            url: Some(trimmed.clone()),
            title: Some("Clipboard Link".to_string()),
            text: None,
            auto_open: false,
            position_ms: None,
            target: Some("tv".to_string()),
        },
    );
    if let Ok(json) = serde_json::to_string(&handoff) {
        let _ = ctx.outbound_tx.send(json);
    }

    let cast = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::CastIntent {
            url: trimmed.clone(),
            media_type: "video".to_string(),
            action: "play".to_string(),
            title: Some("Clipboard Link".to_string()),
            position_ms: Some(0),
            encrypted_token: None,
            ws_port: Some(WS_PORT),
        },
    );
    if let Ok(json) = serde_json::to_string(&cast) {
        let _ = ctx.outbound_tx.send(json);
    }

    Ok(trimmed)
}

#[tauri::command]
fn open_local_path(path: String) -> Result<(), String> {
    let root = std::fs::canonicalize(media_server::received_dir())
        .map_err(|e| format!("Downloads directory error: {}", e))?;
    let target = std::fs::canonicalize(&path).map_err(|_| "File no longer exists".to_string())?;
    if !target.starts_with(&root) || !target.is_file() {
        return Err("Can only open files inside ~/Downloads/Ecosystem".to_string());
    }
    desktop_notify::open_path_safe(&target)
}

#[tauri::command]
fn start_guest_remote(ctx: State<'_, AppContext>, ttl_mins: Option<u64>) -> GuestRemoteStatus {
    let ip = local_ip_address::local_ip()
        .map(|addr| addr.to_string())
        .unwrap_or_else(|_| "127.0.0.1".to_string());
    let secs = ttl_mins
        .map(|m| m.saturating_mul(60))
        .unwrap_or(DEFAULT_GUEST_TTL_SECS);
    ctx.guest_remote.start(&ip, MEDIA_PORT, secs)
}

#[tauri::command]
fn approve_guest_remote(ctx: State<'_, AppContext>, approved: bool) -> GuestRemoteStatus {
    let ip = local_ip_address::local_ip()
        .map(|addr| addr.to_string())
        .unwrap_or_else(|_| "127.0.0.1".to_string());
    ctx.guest_remote.approve(approved, &ip, MEDIA_PORT)
}

#[tauri::command]
fn revoke_guest_remote(ctx: State<'_, AppContext>) -> GuestRemoteStatus {
    ctx.guest_remote.revoke();
    GuestRemoteStatus::default()
}

#[cfg(target_os = "linux")]
fn install_linux_hicolor_icons(home: &str) -> Result<bool, String> {
    let hicolor_root = PathBuf::from(home).join(".local/share/icons/hicolor");
    let entries: [(&str, &[u8]); 4] = [
        ("32x32/apps", include_bytes!("../icons/32x32.png")),
        ("128x128/apps", include_bytes!("../icons/128x128.png")),
        ("256x256/apps", include_bytes!("../icons/128x128@2x.png")),
        ("512x512/apps", include_bytes!("../icons/icon.png")),
    ];
    let mut updated = false;
    for (subdir, bytes) in entries {
        let dir = hicolor_root.join(subdir);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let dest = dir.join("ecosystem-pc.png");
        let matches = std::fs::read(&dest)
            .map(|existing| existing.as_slice() == bytes)
            .unwrap_or(false);
        if !matches {
            std::fs::write(&dest, bytes).map_err(|e| e.to_string())?;
            updated = true;
        }
    }
    if updated {
        let _ = std::process::Command::new("gtk-update-icon-cache")
            .args(["-f", "-t", "--ignore-theme-index"])
            .arg(&hicolor_root)
            .status();
        let _ = std::process::Command::new("kbuildsycoca6").status();
    }
    Ok(updated)
}

#[tauri::command]
fn install_kde_launcher() -> Result<String, String> {
    #[cfg(target_os = "linux")]
    {
        let home = std::env::var("HOME").map_err(|_| "HOME not set".to_string())?;
        let _ = install_linux_hicolor_icons(&home);
        let apps_dir = PathBuf::from(&home).join(".local/share/applications");
        std::fs::create_dir_all(&apps_dir).map_err(|e| e.to_string())?;
        let exe = std::env::current_exe()
            .ok()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| "ecosystem-pc".to_string());
        let send_bin = PathBuf::from(&home)
            .join(".local/bin/ecosystem-send")
            .to_string_lossy()
            .to_string();
        let desktop_path = apps_dir.join("ecosystem-pc.desktop");
        let content = format!(
            "[Desktop Entry]\nType=Application\nName=Ecosystem PC Hub\nGenericName=Cross-Device Continuity Hub\nComment=Encrypted LAN Continuity for Linux, Android Phone & Android TV\nExec={0}\nIcon=ecosystem-pc\nStartupWMClass=ecosystem-pc\nTerminal=false\nCategories=Utility;Network;\nKeywords=airdrop;continuity;phone;tv;clipboard;webcam;krunner;\nActions=SendToPhone;SendToTV;ControlTvMouse;ToggleWidget;OpenHub;\nStartupNotify=true\n\n[Desktop Action SendToPhone]\nName=Send File to Phone\nIcon=phone\nExec={1} --target phone --pick\n\n[Desktop Action SendToTV]\nName=Send File to Android TV\nIcon=video-television\nExec={1} --target tv --pick\n\n[Desktop Action ControlTvMouse]\nName=Control Android TV Mouse (Ctrl+Shift+M)\nIcon=input-mouse\nExec={0} --toggle-tv-mouse\n\n[Desktop Action ToggleWidget]\nName=Desktop Widget (Ctrl+Shift+E)\nIcon=ecosystem-pc\nExec={0} --toggle-widget\n\n[Desktop Action OpenHub]\nName=Open Ecosystem Hub\nIcon=ecosystem-pc\nExec={0}\n",
            exe, send_bin
        );
        std::fs::write(&desktop_path, content).map_err(|e| e.to_string())?;

        let send_phone = format!(
            "[Desktop Entry]\nType=Application\nName=Send File to Phone (Ecosystem)\nGenericName=Quick Share to Phone\nComment=Pick a file and send via Ecosystem to your Android Phone\nExec={} --target phone --pick\nIcon=document-send\nTerminal=false\nCategories=Utility;Network;\nKeywords=send;phone;airdrop;file;ecosystem;\n",
            send_bin
        );
        let _ = std::fs::write(apps_dir.join("ecosystem-send-phone.desktop"), send_phone);

        let send_tv = format!(
            "[Desktop Entry]\nType=Application\nName=Send File to Android TV (Ecosystem)\nGenericName=Quick Share to TV\nComment=Pick a file and send via Ecosystem to your Android TV\nExec={} --target tv --pick\nIcon=video-television\nTerminal=false\nCategories=Utility;Network;\nKeywords=send;tv;airdrop;file;ecosystem;\n",
            send_bin
        );
        let _ = std::fs::write(apps_dir.join("ecosystem-send-tv.desktop"), send_tv);

        let _ = global_shortcut::register_kde_kglobalaccel_shortcut(&exe);

        let _ = std::process::Command::new("update-desktop-database")
            .arg(&apps_dir)
            .status();
        let _ = std::process::Command::new("kbuildsycoca6").status();

        Ok(desktop_path.to_string_lossy().to_string())
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err("KDE launcher install is Linux-only".to_string())
    }
}

#[tauri::command]
fn open_received_folder() -> Result<(), String> {
    let dir = media_server::received_dir();
    #[cfg(target_os = "windows")]
    let mut cmd = std::process::Command::new("explorer");
    #[cfg(target_os = "macos")]
    let mut cmd = std::process::Command::new("open");
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let mut cmd = std::process::Command::new("xdg-open");

    cmd.arg(dir)
        .spawn()
        .map_err(|e| format!("Failed to open folder: {}", e))?;
    Ok(())
}

#[tauri::command]
fn cast_local_file(
    ctx: State<'_, AppContext>,
    file_path: String,
    media_type: String,
    title: Option<String>,
    target_ip: Option<String>,
) -> Result<String, String> {
    let path = PathBuf::from(&file_path);
    if !path.exists() {
        return Err(format!("File does not exist: {}", file_path));
    }
    let allowed_ip = target_ip.and_then(|s| s.parse().ok());
    let token = ctx.media_registry.register_cast(path, allowed_ip, None);
    let ip = local_ip_address::local_ip()
        .map(|addr| addr.to_string())
        .unwrap_or_else(|_| "127.0.0.1".to_string());
    let stream_url = format!("http://{}:{}/media/{}", ip, MEDIA_PORT, token);

    let envelope = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::CastIntent {
            url: stream_url.clone(),
            media_type,
            action: "play".to_string(),
            title,
            position_ms: Some(0),
            encrypted_token: Some(token),
            ws_port: Some(WS_PORT),
        },
    );

    if let Ok(serialized) = serde_json::to_string(&envelope) {
        let _ = ctx.outbound_tx.send(serialized);
    }

    Ok(stream_url)
}

static LAST_OVERLAY_TOGGLE_MS: AtomicU64 = AtomicU64::new(0);
static LAST_POPOVER_TOGGLE_MS: AtomicU64 = AtomicU64::new(0);

pub fn show_main_window_internal(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

pub fn hide_main_popover_internal(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
}

pub fn toggle_main_popover_at_rect(
    app: &tauri::AppHandle,
    tray_rect: Option<tauri::Rect>,
) -> bool {
    let now = crate::protocol::now_millis();
    let prev = LAST_POPOVER_TOGGLE_MS.load(Ordering::Relaxed);
    if now.saturating_sub(prev) < 200 {
        return app
            .get_webview_window("main")
            .and_then(|w| w.is_visible().ok())
            .unwrap_or(false);
    }
    LAST_POPOVER_TOGGLE_MS.store(now, Ordering::Relaxed);

    let Some(window) = app.get_webview_window("main") else {
        return false;
    };
    let visible = window.is_visible().unwrap_or(false);
    if visible {
        let _ = window.hide();
        return false;
    }

    if let Some(rect) = tray_rect {
        let scale = window.scale_factor().unwrap_or(1.0);
        let pos = rect.position.to_physical::<f64>(scale);
        let size = rect.size.to_physical::<f64>(scale);
        if size.width > 0.0 && size.height > 0.0 {
            let win_w = 392.0 * scale;
            let win_h = 600.0 * scale;
            let mut target_x = pos.x + (size.width / 2.0) - (win_w / 2.0);
            let mut target_y = pos.y + size.height + (8.0 * scale);
            if let Ok(Some(monitor)) = window.current_monitor() {
                let m_pos = monitor.position();
                let m_size = monitor.size();
                let min_x = m_pos.x as f64 + 8.0 * scale;
                let max_x = m_pos.x as f64 + m_size.width as f64 - win_w - 8.0 * scale;
                let max_y = m_pos.y as f64 + m_size.height as f64 - win_h - 8.0 * scale;
                if target_y > max_y {
                    target_y = (pos.y - win_h - 8.0 * scale).max(m_pos.y as f64 + 8.0 * scale);
                }
                if max_x >= min_x {
                    target_x = target_x.clamp(min_x, max_x);
                }
            }
            let _ = window.set_position(tauri::PhysicalPosition::new(
                target_x.round() as i32,
                target_y.round() as i32,
            ));
        }
    }

    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
    true
}

pub fn toggle_main_popover_internal(app: &tauri::AppHandle) -> bool {
    toggle_main_popover_at_rect(app, None)
}

#[tauri::command]
fn toggle_main_popover(app: tauri::AppHandle) -> bool {
    toggle_main_popover_internal(&app)
}

#[tauri::command]
fn hide_main_popover(app: tauri::AppHandle) {
    hide_main_popover_internal(&app);
}

#[tauri::command]
fn get_popover_shortcut_label() -> String {
    global_shortcut::active_popover_shortcut_label()
}

#[tauri::command]
fn rescan_mdns(ctx: State<'_, AppContext>) -> Result<String, String> {
    let mut guard = ctx
        .advertiser
        .lock()
        .map_err(|_| "mDNS advertiser lock poisoned".to_string())?;
    if let Some(old) = guard.take() {
        old.shutdown();
    }
    let next = DiscoveryAdvertiser::start(
        &ctx.device_id,
        &ctx.device_name,
        WS_PORT,
        &ctx.pairing.fingerprint(),
    )
    .map_err(|e| format!("mDNS rescan failed: {}", e))?;
    *guard = Some(next);
    Ok("mDNS re-announced".to_string())
}

pub fn show_tv_mouse_overlay_internal(app: &tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("tv_mouse_overlay") {
        let _ = win.set_always_on_top(true);
        let _ = win.maximize();
        let _ = win.set_fullscreen(true);
        let _ = win.show();
        let _ = win.set_focus();
        let _ = win.emit("tv-mouse-overlay-state", true);
    }
}

pub fn hide_tv_mouse_overlay_internal(app: &tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("tv_mouse_overlay") {
        let _ = win.emit("tv-mouse-overlay-state", false);
        let _ = win.set_fullscreen(false);
        let _ = win.hide();
    }
}

pub fn toggle_tv_mouse_overlay_internal(app: &tauri::AppHandle) -> bool {
    let now = crate::protocol::now_millis();
    let prev = LAST_OVERLAY_TOGGLE_MS.load(Ordering::Relaxed);
    if now.saturating_sub(prev) < 250 {
        return app
            .get_webview_window("tv_mouse_overlay")
            .and_then(|w| w.is_visible().ok())
            .unwrap_or(false);
    }
    LAST_OVERLAY_TOGGLE_MS.store(now, Ordering::Relaxed);

    let currently_visible = app
        .get_webview_window("tv_mouse_overlay")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false);
    if currently_visible {
        hide_tv_mouse_overlay_internal(app);
        false
    } else {
        show_tv_mouse_overlay_internal(app);
        true
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DesktopWidgetPrefs {
    pub show_on_boot: bool,
    pub pinned: bool,
    pub compact: bool,
}

impl Default for DesktopWidgetPrefs {
    fn default() -> Self {
        Self {
            show_on_boot: true,
            pinned: false,
            compact: false,
        }
    }
}

fn widget_prefs_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .map(|h| h.join(".config"))
        })
        .unwrap_or_else(std::env::temp_dir);
    base.join("ecosystem-pc").join("widget_prefs.json")
}

pub fn load_widget_prefs_from(path: &std::path::Path) -> DesktopWidgetPrefs {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<DesktopWidgetPrefs>(&raw).ok())
        .unwrap_or_default()
}

pub fn save_widget_prefs_to(path: &std::path::Path, prefs: &DesktopWidgetPrefs) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(prefs) {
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

fn apply_widget_window_prefs(win: &tauri::WebviewWindow, prefs: &DesktopWidgetPrefs) {
    let _ = win.set_always_on_top(prefs.pinned);
    let height = if prefs.compact { 150.0 } else { 580.0 };
    let _ = win.set_size(tauri::Size::Logical(tauri::LogicalSize::new(376.0, height)));
}

static LAST_WIDGET_TOGGLE_MS: AtomicU64 = AtomicU64::new(0);

pub fn show_desktop_widget_internal(app: &tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("desktop_widget") {
        let prefs = load_widget_prefs_from(&widget_prefs_path());
        apply_widget_window_prefs(&win, &prefs);
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

pub fn hide_desktop_widget_internal(app: &tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("desktop_widget") {
        let _ = win.hide();
    }
}

pub fn toggle_desktop_widget_internal(app: &tauri::AppHandle) -> bool {
    let now = crate::protocol::now_millis();
    let prev = LAST_WIDGET_TOGGLE_MS.load(Ordering::Relaxed);
    if now.saturating_sub(prev) < 220 {
        return app
            .get_webview_window("desktop_widget")
            .and_then(|w| w.is_visible().ok())
            .unwrap_or(false);
    }
    LAST_WIDGET_TOGGLE_MS.store(now, Ordering::Relaxed);

    let visible = app
        .get_webview_window("desktop_widget")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false);
    if visible {
        hide_desktop_widget_internal(app);
        false
    } else {
        show_desktop_widget_internal(app);
        true
    }
}

#[tauri::command]
fn toggle_desktop_widget(app: tauri::AppHandle) -> bool {
    toggle_desktop_widget_internal(&app)
}

#[tauri::command]
fn open_main_hub(app: tauri::AppHandle) {
    show_main_window_internal(&app);
}

#[tauri::command]
fn get_desktop_widget_prefs() -> DesktopWidgetPrefs {
    load_widget_prefs_from(&widget_prefs_path())
}

#[tauri::command]
fn set_desktop_widget_prefs(
    app: tauri::AppHandle,
    show_on_boot: Option<bool>,
    pinned: Option<bool>,
    compact: Option<bool>,
) -> DesktopWidgetPrefs {
    let path = widget_prefs_path();
    let mut prefs = load_widget_prefs_from(&path);
    if let Some(v) = show_on_boot {
        prefs.show_on_boot = v;
    }
    if let Some(v) = pinned {
        prefs.pinned = v;
    }
    if let Some(v) = compact {
        prefs.compact = v;
    }
    save_widget_prefs_to(&path, &prefs);
    if let Some(win) = app.get_webview_window("desktop_widget") {
        apply_widget_window_prefs(&win, &prefs);
    }
    prefs
}

#[tauri::command]
fn get_dynamic_lock_config(ctx: State<'_, AppContext>) -> DynamicLockConfig {
    ctx.dynamic_lock.get_config()
}

#[tauri::command]
fn set_dynamic_lock_config(
    ctx: State<'_, AppContext>,
    config: DynamicLockConfig,
) -> Result<DynamicLockConfig, String> {
    ctx.dynamic_lock.set_config(config)
}

#[tauri::command]
fn list_paired_bt_devices(ctx: State<'_, AppContext>) -> Vec<BtPairedDevice> {
    ctx.dynamic_lock.list_paired_devices()
}

#[tauri::command]
fn get_dynamic_lock_status(ctx: State<'_, AppContext>) -> DynamicLockStatus {
    ctx.dynamic_lock.get_status_with_service(&ctx.service_state)
}

#[tauri::command]
fn test_dynamic_lock(ctx: State<'_, AppContext>) -> Result<String, String> {
    ctx.dynamic_lock.trigger_test_lock()
}

#[tauri::command]
fn get_phone_mount_status(ctx: State<'_, AppContext>) -> PhoneMountStatus {
    ctx.service_state.files_mount.status()
}

pub(crate) async fn ensure_phone_storage_ready(app: &tauri::AppHandle) -> Option<PixelMediaEndpoint> {
    let ctx = app.state::<AppContext>();
    if let Some(ep) = ctx.service_state.files_mount.media_endpoint() {
        return Some(ep);
    }
    let peer_id = ctx
        .service_state
        .resolve_session_target(None, Some("phone"))
        .ok()?;
    ctx.service_state
        .session_grants
        .grant(SessionCapability::Storage, &peer_id);
    let notified = ctx.service_state.files_mount.status_notify.notified();
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::StorageMountControl {
            action: "start".to_string(),
            protocol: Some("webdav".to_string()),
        },
    );
    if let Ok(json) = serde_json::to_string(&env) {
        let _ = ctx.outbound_tx.send(json);
    }
    let _ = tokio::time::timeout(std::time::Duration::from_secs(4), notified).await;
    ctx.service_state.files_mount.media_endpoint()
}

pub(crate) async fn get_pixel_media_endpoint_json_internal(app: &tauri::AppHandle) -> String {
    match ensure_phone_storage_ready(app).await {
        Some(ep) => serde_json::to_string(&ep).unwrap_or_else(|_| r#"{"online":false}"#.to_string()),
        None => r#"{"online":false}"#.to_string(),
    }
}

#[cfg(unix)]
fn send_gallery_open_pixel_ipc() -> bool {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;

    let path = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .map(|d| d.join("ecosystem-gallery.sock"))
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join(".config/ecosystem-gallery/gallery.sock")
        });
    if !path.exists() {
        return false;
    }
    let Ok(mut stream) = UnixStream::connect(&path) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(1)));
    if stream.write_all(b"open_pixel_tab\n").is_err() || stream.flush().is_err() {
        return false;
    }
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return false;
    }
    line.contains("\"ok\":true")
}

#[cfg(not(unix))]
fn send_gallery_open_pixel_ipc() -> bool {
    false
}

#[tauri::command]
async fn open_pixel_photos_in_gallery(app: tauri::AppHandle) -> Result<String, String> {
    let _ = ensure_phone_storage_ready(&app).await;
    if send_gallery_open_pixel_ipc() {
        return Ok("Opened Pixel Photos in Ecosystem Gallery".to_string());
    }
    #[cfg(target_os = "linux")]
    {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            candidates.push(home.join(".local/bin/ecosystem-gallery"));
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.join("ecosystem-gallery"));
            }
        }
        candidates.push(PathBuf::from("ecosystem-gallery"));

        for bin in candidates {
            let exists = bin.as_os_str() == "ecosystem-gallery" || bin.exists();
            if !exists {
                continue;
            }
            if std::process::Command::new(&bin)
                .arg("--pixel")
                .spawn()
                .is_ok()
            {
                return Ok("Launched Ecosystem Gallery (Pixel tab)".to_string());
            }
        }
        Err("ecosystem-gallery not found (install to ~/.local/bin/ecosystem-gallery)".to_string())
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err("Ecosystem Gallery is Linux-only".to_string())
    }
}

#[tauri::command]
async fn mount_phone_files_in_dolphin(
    ctx: State<'_, AppContext>,
    subpath: Option<String>,
) -> Result<PhoneMountStatus, String> {
    let peer_id = ctx
        .service_state
        .resolve_session_target(None, Some("phone"))?;
    ctx.service_state
        .session_grants
        .grant(SessionCapability::Storage, &peer_id);

    if !ctx.service_state.files_mount.is_ready_to_open() {
        let notified = ctx.service_state.files_mount.status_notify.notified();
        let env = WireEnvelope::new(
            ctx.device_id.clone(),
            EcosystemEvent::StorageMountControl {
                action: "start".to_string(),
                protocol: Some("webdav".to_string()),
            },
        );
        if let Ok(json) = serde_json::to_string(&env) {
            let _ = ctx.outbound_tx.send(json);
        }
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), notified).await;
    }

    ctx.service_state
        .files_mount
        .open_in_dolphin_subpath(subpath.as_deref())
}

#[tauri::command]
fn unmount_phone_files(ctx: State<'_, AppContext>) -> PhoneMountStatus {
    let env = WireEnvelope::new(
        ctx.device_id.clone(),
        EcosystemEvent::StorageMountControl {
            action: "stop".to_string(),
            protocol: Some("webdav".to_string()),
        },
    );
    if let Ok(json) = serde_json::to_string(&env) {
        let _ = ctx.outbound_tx.send(json);
    }
    ctx.service_state
        .session_grants
        .revoke(SessionCapability::Storage);
    ctx.service_state.files_mount.unmount_local();
    ctx.service_state.files_mount.status()
}

#[tauri::command]
fn toggle_tv_mouse_overlay(app: tauri::AppHandle) -> bool {
    toggle_tv_mouse_overlay_internal(&app)
}

#[tauri::command]
fn close_tv_mouse_overlay(app: tauri::AppHandle) {
    hide_tv_mouse_overlay_internal(&app);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let launch_action = global_shortcut::parse_launch_args(std::env::args());
    if global_shortcut::try_forward_to_running_instance(launch_action) {
        return;
    }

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

    let advertiser = DiscoveryAdvertiser::start(
        &device_id,
        &device_name,
        WS_PORT,
        &pairing.fingerprint(),
    )
    .map_err(|err| eprintln!("[Ecosystem][mDNS] Failed to advertise: {:?}", err))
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

    let dynamic_lock = Arc::new(DynamicLockManager::new());
    let dynamic_lock_for_setup = Arc::clone(&dynamic_lock);
    let service_state_for_dynlock = Arc::clone(&service_state);

    let app_ctx = AppContext {
        device_id: device_id.clone(),
        device_name,
        pairing: Arc::clone(&pairing),
        trust_circle: Arc::clone(&trust_circle),
        sessions: Arc::clone(&sessions),
        transfers: Arc::clone(&transfers),
        service_state: Arc::clone(&service_state),
        media_registry: media_registry.clone(),
        guest_remote: Arc::new(GuestRemoteManager::new()),
        dynamic_lock,
        outbound_tx: outbound_tx.clone(),
        advertiser: std::sync::Mutex::new(advertiser),
    };

    let guest_remote_for_server = Arc::clone(&app_ctx.guest_remote);

    let service_state_for_exit = Arc::clone(&service_state);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--background"]),
        ))
        .manage(app_ctx)
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if window.label() == "tv_mouse_overlay" {
                    hide_tv_mouse_overlay_internal(window.app_handle());
                } else {
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_hub_status,
            enable_pairing_mode,
            disable_pairing_mode,
            rotate_pairing_pin,
            approve_pending_pair,
            pair_smart_tv_adb,
            resolve_transfer_prompt,
            cancel_transfer,
            clear_finished_transfers,
            get_gallery_upload_status,
            set_gallery_upload_paused,
            revoke_peer,
            update_peer_permissions,
            apply_permission_preset,
            clear_notifications,
            reply_notification,
            dismiss_notification,
            send_handoff_url,
            handoff_current_media,
            handoff_tv_media_to_pc,
            open_handoff_url,
            clear_handoffs,
            control_pc_media,
            control_tv_media,
            control_phone_media,
            start_tv_voice_search,
            stop_tv_voice_search,
            set_tv_voice_config,
            submit_tv_voice_query,
            start_audio_sink,
            stop_audio_sink,
            start_continuity_mic,
            stop_continuity_mic,
            get_mic_status,
            set_mic_muted,
            start_continuity_camera,
            stop_continuity_camera,
            switch_camera_lens,
            get_camera_preview,
            open_webcam_test_preview,
            close_webcam_test_preview,
            get_webcam_status,
            start_display_stream,
            stop_display_stream,
            set_universal_control,
            universal_control_move,
            universal_control_set_pos,
            universal_control_click,
            universal_control_swipe,
            cast_local_file,
            list_adb_targets,
            list_desk_apps,
            launch_desk_app,
            desk_capture_action,
            get_desk_capture_status,
            send_device_key,
            send_device_text,
            send_device_tap,
            send_device_mouse_move,
            send_device_mouse_click,
            send_device_mouse_scroll,
            hide_device_mouse,
            send_device_swipe,
            launch_device_app,
            open_live_mirror,
            capture_device_screen,
            pick_local_file,
            send_file_to_device,
            list_received_files,
            open_received_folder,
            get_autostart_enabled,
            set_autostart_enabled,
            ring_device,
            request_phone_capture,
            send_device_quick_action,
            request_phone_storage_list,
            pull_phone_storage_file,
            check_for_updates,
            install_kde_launcher,
            run_ecosystem_doctor,
            sync_theme,
            sync_trust_circle,
            export_trust_circle_backup,
            import_trust_circle_backup,
            toggle_pin_clipboard_item,
            apply_clipboard_history_item,
            clear_unpinned_clipboard_history,
            cast_clipboard_url,
            open_local_path,
            start_guest_remote,
            approve_guest_remote,
            revoke_guest_remote,
            toggle_tv_mouse_overlay,
            close_tv_mouse_overlay,
            toggle_main_popover,
            hide_main_popover,
            get_popover_shortcut_label,
            rescan_mdns,
            toggle_desktop_widget,
            open_main_hub,
            get_desktop_widget_prefs,
            set_desktop_widget_prefs,
            get_dynamic_lock_config,
            set_dynamic_lock_config,
            list_paired_bt_devices,
            get_dynamic_lock_status,
            test_dynamic_lock,
            get_phone_mount_status,
            open_pixel_photos_in_gallery,
            mount_phone_files_in_dolphin,
            unmount_phone_files
        ])
        .setup(move |app| {
            #[cfg(target_os = "linux")]
            if let Ok(home) = std::env::var("HOME") {
                let _ = install_linux_hicolor_icons(&home);
            }
            let _ = tray::setup_tray(app);
            DynamicLockManager::start_watcher(
                Arc::clone(&dynamic_lock_for_setup),
                service_state_for_dynlock,
            );
            global_shortcut::start_ipc_listener(app.handle().clone());
            global_shortcut::start_global_shortcut_listener(app.handle().clone());

            let show_widget_on_boot = load_widget_prefs_from(&widget_prefs_path()).show_on_boot;
            match launch_action {
                global_shortcut::LaunchAction::ShowMain
                | global_shortcut::LaunchAction::TogglePopover => {
                    show_main_window_internal(app.handle());
                    if show_widget_on_boot && matches!(launch_action, global_shortcut::LaunchAction::ShowMain) {
                        let app_handle = app.handle().clone();
                        tauri::async_runtime::spawn(async move {
                            tokio::time::sleep(std::time::Duration::from_millis(350)).await;
                            show_desktop_widget_internal(&app_handle);
                        });
                    }
                }
                global_shortcut::LaunchAction::ToggleTvMouse => {
                    let app_handle = app.handle().clone();
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(std::time::Duration::from_millis(350)).await;
                        show_tv_mouse_overlay_internal(&app_handle);
                    });
                }
                global_shortcut::LaunchAction::ToggleWidget => {
                    let app_handle = app.handle().clone();
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(std::time::Duration::from_millis(350)).await;
                        show_desktop_widget_internal(&app_handle);
                    });
                }
                global_shortcut::LaunchAction::Background => {
                    println!("[Ecosystem] Started silently in background tray mode (--background)");
                    if show_widget_on_boot {
                        let app_handle = app.handle().clone();
                        tauri::async_runtime::spawn(async move {
                            tokio::time::sleep(std::time::Duration::from_millis(350)).await;
                            show_desktop_widget_internal(&app_handle);
                        });
                    }
                }
            }

            let ws_state = Arc::clone(&service_state);
            tauri::async_runtime::spawn(async move {
                if let Err(e) = network_listener::start_ecosystem_listener(WS_PORT, ws_state).await
                {
                    eprintln!("[Ecosystem] Fatal listener error: {}", e);
                }
            });

            let cb_device = device_id.clone();
            let cb_handle = Arc::clone(&service_state.clipboard);
            let cb_echo = Arc::clone(&service_state.last_remote_clipboard);
            let cb_history = Arc::clone(&service_state.clipboard_history);
            let cb_tx = outbound_tx.clone();
            tauri::async_runtime::spawn(async move {
                clipboard_watcher::start_clipboard_watcher(
                    cb_device,
                    cb_handle,
                    cb_echo,
                    cb_history,
                    cb_tx,
                )
                .await;
            });

            let media_reg = media_registry.clone();
            let guest_mgr = Arc::clone(&guest_remote_for_server);
            let guest_state = Arc::clone(&service_state);
            let guest_sink: guest_remote::GuestInputCallback =
                Arc::new(move |ev| guest_state.dispatch_guest_input(ev));
            tauri::async_runtime::spawn(async move {
                if let Err(e) =
                    media_server::start_media_server(MEDIA_PORT, media_reg, guest_mgr, guest_sink)
                        .await
                {
                    eprintln!("[Ecosystem][Media] Fatal server error: {}", e);
                }
            });

            let mpris_device = device_id.clone();
            let mpris_state = Arc::clone(&service_state.current_media);
            let mpris_tx = outbound_tx.clone();
            tauri::async_runtime::spawn(async move {
                mpris_bridge::start_mpris_watcher(mpris_device, mpris_state, mpris_tx).await;
            });

            let tv_media_device = device_id.clone();
            let tv_media_state = Arc::clone(&service_state.tv_media);
            let tv_voice_mgr = Arc::clone(&service_state.tv_voice);
            let tv_media_pairing = Arc::clone(&service_state.pairing);
            let tv_media_adb = service_state.adb_tx.clone();
            let tv_media_tx = outbound_tx.clone();
            let tv_media_notify = Arc::clone(&service_state.tv_media_refresh);
            tauri::async_runtime::spawn(async move {
                tv_adb_bridge::start_tv_media_watcher(
                    tv_media_device,
                    tv_media_state,
                    tv_voice_mgr,
                    tv_media_pairing,
                    tv_media_adb,
                    tv_media_tx,
                    tv_media_notify,
                )
                .await;
            });

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(move |_app_handle, event| {
            if matches!(
                event,
                tauri::RunEvent::Exit | tauri::RunEvent::ExitRequested { .. }
            ) {
                let _ = service_state_for_exit
                    .input_tx
                    .send(crate::input_engine::InputCommand::ReleaseAll);
                let _ = service_state_for_exit
                    .desk_companion
                    .stop_recording_graceful();
                service_state_for_exit.camera.end_incoming_stream();
                service_state_for_exit.files_mount.cleanup_all();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_widget_prefs_roundtrip_and_defaults() {
        let missing = std::env::temp_dir().join(format!(
            "eco_widget_prefs_missing_{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&missing);
        assert_eq!(
            load_widget_prefs_from(&missing),
            DesktopWidgetPrefs {
                show_on_boot: true,
                pinned: false,
                compact: false,
            }
        );

        let path = std::env::temp_dir().join(format!(
            "eco_widget_prefs_test_{}.json",
            std::process::id()
        ));
        let next = DesktopWidgetPrefs {
            show_on_boot: false,
            pinned: true,
            compact: true,
        };
        save_widget_prefs_to(&path, &next);
        assert_eq!(load_widget_prefs_from(&path), next);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn parse_dialog_stdout_trims_and_rejects_empty() {
        assert_eq!(parse_dialog_stdout(""), None);
        assert_eq!(parse_dialog_stdout("   \n\t "), None);
        assert_eq!(
            parse_dialog_stdout("/home/user/video.mp4\n"),
            Some("/home/user/video.mp4".to_string())
        );
    }
}
