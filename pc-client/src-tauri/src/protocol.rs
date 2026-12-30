use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

use crate::trust_circle::{DeviceCertificate, TrustCircleSyncPayload};

pub const PROTOCOL_MAJOR: u32 = 1;
pub const PROTOCOL_MINOR: u32 = 1;
pub const SUPPORTED_PROTOCOL_RANGE: &str = "1.0..1.1";

pub const E_PROTOCOL_VERSION: &str = "E_PROTOCOL_VERSION";
pub const E_UNSUPPORTED_TYPE: &str = "E_UNSUPPORTED_TYPE";
pub const E_BAD_REQUEST: &str = "E_BAD_REQUEST";
pub const E_FORBIDDEN: &str = "E_FORBIDDEN";
pub const E_BUSY: &str = "E_BUSY";
pub const E_TOO_LARGE: &str = "E_TOO_LARGE";

pub const BASELINE_V10_CAPS: &[&str] = &["cast", "clipboard", "input"];
pub const DEFAULT_PC_CAPS: &[&str] = &[
    "accessibility_input",
    "audio_stream",
    "camera_capture",
    "camera_stream",
    "cast",
    "clipboard",
    "clipboard_image",
    "desk_companion",
    "display_stream",
    "encrypted_cast",
    "files.v2",
    "find_device",
    "h264_stream",
    "handoff",
    "input",
    "media_control",
    "mic_stream",
    "notifications",
    "quick_actions",
    "storage_browser",
    "telemetry",
    "theme_sync",
    "trust_circle",
    "tv_adb",
    "tv_voice_search",
    "universal_control",
];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct ProtocolVersion {
    pub major: u32,
    pub minor: u32,
}

impl ProtocolVersion {
    pub const V1_0: Self = Self { major: 1, minor: 0 };
    pub const CURRENT: Self = Self {
        major: PROTOCOL_MAJOR,
        minor: PROTOCOL_MINOR,
    };

    pub fn is_compatible_with(&self, local: Self) -> bool {
        self.major == local.major
    }
}

/// Canonical JSON representation of `(proto, caps)` hashed into both handshake signatures
/// so an active MITM cannot strip or alter negotiated capabilities.
pub fn canonical_hello_json(proto: ProtocolVersion, caps: &[String]) -> String {
    let unique_sorted: BTreeSet<&str> = caps.iter().map(|s| s.as_str()).collect();
    let caps_vec: Vec<&str> = unique_sorted.into_iter().collect();
    let caps_json = serde_json::to_string(&caps_vec).unwrap_or_else(|_| "[]".to_string());
    format!(
        "{{\"caps\":{},\"proto\":{{\"major\":{},\"minor\":{}}}}}",
        caps_json, proto.major, proto.minor
    )
}

pub fn hello_caps_hash(proto: ProtocolVersion, caps: &[String]) -> [u8; 32] {
    let canonical = canonical_hello_json(proto, caps);
    Sha256::digest(canonical.as_bytes()).into()
}

pub fn default_pc_caps() -> Vec<String> {
    DEFAULT_PC_CAPS.iter().map(|s| (*s).to_string()).collect()
}

pub fn baseline_v10_caps() -> Vec<String> {
    BASELINE_V10_CAPS.iter().map(|s| (*s).to_string()).collect()
}

pub fn intersect_caps(local: &[String], remote: &[String]) -> Vec<String> {
    let local_set: BTreeSet<&str> = local.iter().map(|s| s.as_str()).collect();
    let remote_set: BTreeSet<&str> = remote.iter().map(|s| s.as_str()).collect();
    local_set
        .intersection(&remote_set)
        .map(|s| (*s).to_string())
        .collect()
}

/// Shared tagged-union wire protocol matching `/proto/events.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireEnvelope {
    pub device_id: String,
    pub timestamp: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub ref_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    #[serde(flatten)]
    pub event: EcosystemEvent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum EcosystemEvent {
    #[serde(rename = "mouse_move")]
    MouseMove {
        dx: f32,
        dy: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
    },

    #[serde(rename = "mouse_click")]
    MouseClick {
        button: String,
        state: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
    },

    #[serde(rename = "mouse_scroll")]
    MouseScroll {
        #[serde(default)]
        dx: f32,
        dy: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
    },

    #[serde(rename = "text_input")]
    TextInput {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
    },

    #[serde(rename = "clipboard_sync")]
    ClipboardSync {
        #[serde(default = "default_mime_type")]
        mime_type: String,
        payload: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        content_hash: Option<String>,
    },

    #[serde(rename = "key_action")]
    KeyAction {
        key: String,
        #[serde(default, skip_serializing_if = "is_false")]
        long_press: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
    },

    #[serde(rename = "discovery_beacon")]
    DiscoveryBeacon {
        device_name: String,
        device_type: String,
        ip: String,
        port: u16,
        fingerprint: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        app_version: Option<String>,
    },

    #[serde(rename = "auth_challenge")]
    AuthChallenge {
        nonce: String,
        ephemeral_pubkey: String,
        server_pubkey: String,
        server_signature: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        proto: Option<ProtocolVersion>,
        #[serde(skip_serializing_if = "Option::is_none")]
        caps: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device_cert: Option<DeviceCertificate>,
        #[serde(skip_serializing_if = "Option::is_none")]
        app_version: Option<String>,
    },

    #[serde(rename = "key_exchange")]
    KeyExchange {
        ephemeral_pubkey: String,
        client_nonce: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        proto: Option<ProtocolVersion>,
        #[serde(skip_serializing_if = "Option::is_none")]
        caps: Option<Vec<String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        app_version: Option<String>,
    },

    #[serde(rename = "encrypted_frame")]
    EncryptedFrame { counter: u64, ciphertext: String },

    #[serde(rename = "auth_response")]
    AuthResponse {
        signature: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device_cert: Option<DeviceCertificate>,
    },

    #[serde(rename = "auth_result")]
    AuthResult {
        authenticated: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        session_token: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        negotiated_caps: Option<Vec<String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },

    #[serde(rename = "pair_request")]
    PairRequest {
        pin: String,
        device_name: String,
        device_type: String,
        public_key: String,
        signature: String,
    },

    #[serde(rename = "pair_response")]
    PairResponse {
        accepted: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        public_key: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        session_token: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        negotiated_caps: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trust_circle_sync: Option<TrustCircleSyncPayload>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },

    #[serde(rename = "cast_intent")]
    CastIntent {
        url: String,
        media_type: String,
        action: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        position_ms: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        encrypted_token: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        ws_port: Option<u16>,
    },

    #[serde(rename = "notification_mirror")]
    NotificationMirror {
        notification_id: String,
        package_name: String,
        app_name: String,
        title: String,
        body: String,
        #[serde(default = "default_notification_category")]
        category: String,
        #[serde(default)]
        dismissed: bool,
        #[serde(default)]
        can_reply: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        reply_label: Option<String>,
    },

    #[serde(rename = "launch_app")]
    LaunchApp {
        package_name: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        app_name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
    },

    #[serde(rename = "transfer_offer")]
    TransferOffer {
        transfer_id: String,
        name: String,
        size: u64,
        chunk_size: u32,
        #[serde(default = "default_transfer_direction")]
        direction: String,
    },

    #[serde(rename = "transfer_accept")]
    TransferAccept { transfer_id: String, offset: u64 },

    #[serde(rename = "transfer_reject")]
    TransferReject { transfer_id: String, reason: String },

    #[serde(rename = "transfer_open")]
    TransferOpen {
        transfer_id: String,
        direction: String,
        offset: u64,
    },

    #[serde(rename = "transfer_progress")]
    TransferProgress {
        transfer_id: String,
        bytes_transferred: u64,
        total_bytes: u64,
    },

    #[serde(rename = "transfer_cancel")]
    TransferCancel {
        transfer_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },

    #[serde(rename = "transfer_done")]
    TransferDone {
        transfer_id: String,
        total_bytes: u64,
        sha256: String,
    },

    #[serde(rename = "handoff_activity")]
    HandoffActivity {
        activity_type: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default)]
        auto_open: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        position_ms: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
    },

    #[serde(rename = "notification_action")]
    NotificationAction {
        notification_id: String,
        action: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        reply_text: Option<String>,
    },

    #[serde(rename = "media_state")]
    MediaState {
        player: String,
        status: String,
        title: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        artist: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        album: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        volume: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        can_next: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        can_prev: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        target: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        package_name: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        position_ms: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        can_seek: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        muted: Option<bool>,
    },

    #[serde(rename = "media_control")]
    MediaControl {
        action: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        volume: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        position_ms: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        target: Option<String>,
    },

    #[serde(rename = "device_telemetry")]
    DeviceTelemetry {
        device_type: String,
        battery_pct: u8,
        charging: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        wifi_rssi: Option<i32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        wifi_ssid: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        storage_free_mb: Option<u64>,
    },

    #[serde(rename = "find_device")]
    FindDevice {
        action: String,
        target: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },

    #[serde(rename = "camera_capture")]
    CameraCapture {
        action: String,
        #[serde(default = "default_capture_mode")]
        mode: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        facing: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        image_b64: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        filename: Option<String>,
    },

    #[serde(rename = "remote_pointer")]
    RemotePointer {
        action: String,
        target: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        x: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        y: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        x2: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        y2: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        key: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },

    #[serde(rename = "device_quick_action")]
    DeviceQuickAction {
        action: String,
        target: String,
    },

    #[serde(rename = "storage_list_request")]
    StorageListRequest {
        request_id: String,
        #[serde(default = "default_storage_action")]
        action: String,
        folder: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        rel_path: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
    },

    #[serde(rename = "storage_list_response")]
    StorageListResponse {
        request_id: String,
        folder: String,
        entries: Vec<serde_json::Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },

    #[serde(rename = "storage_mount_control")]
    StorageMountControl {
        action: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        protocol: Option<String>,
    },

    #[serde(rename = "storage_mount_status")]
    StorageMountStatus {
        active: bool,
        protocol: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        host: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        port: Option<u16>,
        #[serde(skip_serializing_if = "Option::is_none")]
        username: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        token: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        roots: Option<Vec<String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        all_files_granted: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },

    #[serde(rename = "trust_circle_sync")]
    TrustCircleSync {
        circle_id: String,
        circle_pubkey: String,
        certificates: Vec<serde_json::Value>,
        crl_version: u64,
        revoked_device_ids: Vec<String>,
        crl_signature: String,
    },

    #[serde(rename = "audio_stream_control")]
    AudioStreamControl {
        action: String,
        #[serde(default = "default_audio_sample_rate")]
        sample_rate: u32,
        #[serde(default = "default_audio_channels")]
        channels: u16,
        #[serde(default = "default_audio_encoding")]
        encoding: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        target: Option<String>,
    },

    #[serde(rename = "mic_stream_control")]
    MicStreamControl {
        action: String,
        #[serde(default = "default_audio_sample_rate")]
        sample_rate: u32,
        #[serde(default = "default_mic_channels")]
        channels: u16,
        #[serde(default = "default_audio_encoding")]
        encoding: String,
    },

    #[serde(rename = "camera_stream_control")]
    CameraStreamControl {
        action: String,
        #[serde(default = "default_camera_width")]
        width: u32,
        #[serde(default = "default_camera_height")]
        height: u32,
        #[serde(default = "default_camera_fps")]
        fps: u32,
        #[serde(default = "default_camera_facing")]
        facing: String,
        #[serde(default = "default_camera_encoding")]
        encoding: String,
    },

    #[serde(rename = "display_stream_control")]
    DisplayStreamControl {
        action: String,
        #[serde(default = "default_display_fps")]
        fps: u32,
        #[serde(default = "default_display_quality")]
        quality: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        codec: Option<String>,
    },

    #[serde(rename = "stream_open")]
    StreamOpen {
        stream_kind: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        sample_rate: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        channels: Option<u16>,
        #[serde(skip_serializing_if = "Option::is_none")]
        width: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        height: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        fps: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        rotation: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        mirror: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        token: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        codec: Option<String>,
    },

    #[serde(rename = "universal_control_state")]
    UniversalControlState {
        active: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        edge: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        target: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        cursor_x: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        cursor_y: Option<f32>,
    },

    #[serde(rename = "tv_voice_search")]
    TvVoiceSearch {
        action: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        query: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        language: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        mic_source: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        rms_db: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        audio_pcm_b64: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        sample_rate: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        app_hint: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },

    #[serde(rename = "theme_sync")]
    ThemeSync {
        seed: u32,
        mode: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        use_dynamic_color: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        preset_id: Option<String>,
    },

    #[serde(rename = "desk_apps_request")]
    DeskAppsRequest {
        request_id: String,
        #[serde(default = "default_true")]
        include_icons: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
    },

    #[serde(rename = "desk_apps_response")]
    DeskAppsResponse {
        request_id: String,
        apps: Vec<serde_json::Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },

    #[serde(rename = "desk_app_launch")]
    DeskAppLaunch {
        desktop_id: String,
        #[serde(default = "default_true")]
        focus_if_running: bool,
    },

    #[serde(rename = "desk_capture")]
    DeskCapture {
        action: String,
        #[serde(default = "default_capture_screen_mode")]
        mode: String,
        #[serde(default = "default_true")]
        copy_to_clipboard: bool,
    },

    #[serde(rename = "desk_capture_result")]
    DeskCaptureResult {
        action: String,
        ok: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        recording: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        saved_path: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },

    #[serde(rename = "desk_power")]
    DeskPower {
        action: String,
    },

    #[serde(rename = "desk_signature")]
    DeskSignature {
        format: String,
        data_b64: String,
        #[serde(default = "default_signature_mode")]
        mode: String,
    },

    #[serde(rename = "desk_input_heartbeat")]
    DeskInputHeartbeat {
        active: bool,
        #[serde(default)]
        release_all: bool,
    },

    #[serde(rename = "error")]
    Error {
        code: String,
        message: String,
        #[serde(default)]
        retryable: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        supported_range: Option<String>,
    },

    #[serde(rename = "ack")]
    Ack {
        ack_seq: u64,
        status: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn default_true() -> bool {
    true
}

fn default_capture_screen_mode() -> String {
    "fullscreen".to_string()
}

fn default_signature_mode() -> String {
    "paste".to_string()
}

fn default_mime_type() -> String {
    "text/plain".to_string()
}

fn default_notification_category() -> String {
    "msg".to_string()
}

fn default_transfer_direction() -> String {
    "upload".to_string()
}

fn default_capture_mode() -> String {
    "photo".to_string()
}

fn default_storage_action() -> String {
    "list".to_string()
}

fn default_audio_sample_rate() -> u32 {
    48_000
}

fn default_audio_channels() -> u16 {
    2
}

fn default_mic_channels() -> u16 {
    1
}

fn default_audio_encoding() -> String {
    "pcm_s16le".to_string()
}

fn default_camera_width() -> u32 {
    1280
}

fn default_camera_height() -> u32 {
    720
}

fn default_camera_fps() -> u32 {
    30
}

fn default_camera_facing() -> String {
    "back".to_string()
}

fn default_camera_encoding() -> String {
    "mjpeg".to_string()
}

fn default_display_fps() -> u32 {
    12
}

fn default_display_quality() -> u32 {
    75
}

pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl WireEnvelope {
    pub fn new(device_id: impl Into<String>, event: EcosystemEvent) -> Self {
        Self {
            device_id: device_id.into(),
            timestamp: now_millis(),
            id: Some(Uuid::new_v4().to_string()),
            ref_id: None,
            seq: None,
            event,
        }
    }

    pub fn with_seq(mut self, seq: u64) -> Self {
        self.seq = Some(seq);
        self
    }

    pub fn with_ref(mut self, ref_id: Option<String>) -> Self {
        self.ref_id = ref_id;
        self
    }

    pub fn error_reply(
        device_id: impl Into<String>,
        code: &str,
        message: impl Into<String>,
        ref_id: Option<String>,
        retryable: bool,
    ) -> Self {
        Self::new(
            device_id,
            EcosystemEvent::Error {
                code: code.to_string(),
                message: message.into(),
                retryable,
                supported_range: if code == E_PROTOCOL_VERSION {
                    Some(SUPPORTED_PROTOCOL_RANGE.to_string())
                } else {
                    None
                },
            },
        )
        .with_ref(ref_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_version_comparison_and_major_compatibility() {
        let v10 = ProtocolVersion::V1_0;
        let v11 = ProtocolVersion::CURRENT;
        let v12 = ProtocolVersion { major: 1, minor: 2 };
        let v20 = ProtocolVersion { major: 2, minor: 0 };

        assert!(v10 < v11);
        assert!(v11 < v12);
        assert!(v10.is_compatible_with(v11));
        assert!(v12.is_compatible_with(v11));
        assert!(!v20.is_compatible_with(v11));
    }

    #[test]
    fn capability_intersection_is_sorted_and_deduplicated() {
        let local = vec![
            "tv_adb".into(),
            "input".into(),
            "files.v2".into(),
            "clipboard".into(),
            "input".into(),
        ];
        let remote = vec!["files.v2".into(), "cast".into(), "input".into()];
        assert_eq!(intersect_caps(&local, &remote), vec!["files.v2", "input"]);
    }

    #[test]
    fn canonical_hello_json_sorts_and_deduplicates_caps() {
        let a = canonical_hello_json(
            ProtocolVersion::CURRENT,
            &["input".into(), "cast".into(), "input".into()],
        );
        let b = canonical_hello_json(
            ProtocolVersion::CURRENT,
            &["cast".into(), "input".into()],
        );
        assert_eq!(
            a,
            r#"{"caps":["cast","input"],"proto":{"major":1,"minor":1}}"#
        );
        assert_eq!(a, b);
    }

    #[test]
    fn fuzz_malformed_envelopes_never_panic_decoder() {
        let mut seed: u64 = 0xD00D_F00D_ABCD_5678;
        let mut next_u64 = || -> u64 {
            seed ^= seed >> 12;
            seed ^= seed << 25;
            seed ^= seed >> 27;
            seed.wrapping_mul(0x2545_F491_4F6C_DD1D)
        };

        let templates = [
            r#"{"type":"transfer_offer","device_id":"p","timestamp":1,"transfer_id":"t","name":"a","size":-1,"chunk_size":1024}"#,
            r#"{"type":"error","device_id":"p","timestamp":1,"code":"E_UNKNOWN","message":"m","retryable":"nope"}"#,
            r#"{"type":"key_exchange","device_id":"p","timestamp":1,"proto":{"major":"one","minor":1}}"#,
            r#"{"type":"mouse_move","device_id":"p","timestamp":1,"dx":null,"dy":0}"#,
            r#"{"type":"encrypted_frame","device_id":"p","timestamp":1,"counter":-5,"ciphertext":123}"#,
            r#"{}"#,
            r#"[]"#,
            r#"null"#,
        ];
        for t in templates {
            let _ = serde_json::from_str::<WireEnvelope>(t);
        }

        // 500 pseudo-random byte/string mutations into the JSON envelope decoder
        let alphabet = b"abcdefghijklmnopqrstuvwxyz0123456789{}\"':,[].-_/\\ \n";
        for _ in 0..500 {
            let len = (next_u64() as usize) % 256;
            let mut s = String::with_capacity(len);
            for _ in 0..len {
                let idx = (next_u64() as usize) % alphabet.len();
                s.push(alphabet[idx] as char);
            }
            let _ = serde_json::from_str::<WireEnvelope>(&s);
        }

        // Roundtrip structured v1.1 error & transfer envelopes
        let err_env = WireEnvelope::error_reply(
            "pc-1",
            E_PROTOCOL_VERSION,
            "Upgrade required",
            Some("id-42".into()),
            false,
        );
        let err_json = serde_json::to_string(&err_env).unwrap();
        let decoded: WireEnvelope = serde_json::from_str(&err_json).unwrap();
        assert_eq!(decoded.ref_id.as_deref(), Some("id-42"));
        match decoded.event {
            EcosystemEvent::Error { code, supported_range, .. } => {
                assert_eq!(code, E_PROTOCOL_VERSION);
                assert_eq!(supported_range.as_deref(), Some(SUPPORTED_PROTOCOL_RANGE));
            }
            other => panic!("expected Error event, got {:?}", other),
        }

        let theme_env = WireEnvelope::new(
            "phone-1",
            EcosystemEvent::ThemeSync {
                seed: 4287737380,
                mode: "dark".to_string(),
                use_dynamic_color: Some(false),
                preset_id: Some("cyber_lime".to_string()),
            },
        );
        let theme_json = serde_json::to_string(&theme_env).unwrap();
        let theme_dec: WireEnvelope = serde_json::from_str(&theme_json).unwrap();
        match theme_dec.event {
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
            other => panic!("expected ThemeSync event, got {:?}", other),
        }

        // Roundtrip KeyAction & LaunchApp with optional target (plus legacy omitted target)
        let key_env = WireEnvelope::new(
            "phone-1",
            EcosystemEvent::KeyAction {
                key: "Backspace".to_string(),
                long_press: false,
                target: Some("tv".to_string()),
            },
        );
        let key_json = serde_json::to_string(&key_env).unwrap();
        let key_dec: WireEnvelope = serde_json::from_str(&key_json).unwrap();
        match key_dec.event {
            EcosystemEvent::KeyAction { key, long_press, target } => {
                assert_eq!(key, "Backspace");
                assert!(!long_press);
                assert_eq!(target.as_deref(), Some("tv"));
            }
            other => panic!("expected KeyAction, got {:?}", other),
        }

        let legacy_key: WireEnvelope = serde_json::from_str(
            r#"{"type":"key_action","device_id":"phone-1","timestamp":1,"key":"Home"}"#,
        )
        .unwrap();
        match legacy_key.event {
            EcosystemEvent::KeyAction { key, long_press, target } => {
                assert_eq!(key, "Home");
                assert!(!long_press);
                assert_eq!(target, None);
            }
            other => panic!("expected legacy KeyAction, got {:?}", other),
        }

        let launch_env = WireEnvelope::new(
            "pc-1",
            EcosystemEvent::LaunchApp {
                package_name: "com.google.android.youtube".to_string(),
                app_name: Some("YouTube".to_string()),
                target: Some("phone".to_string()),
            },
        );
        let launch_dec: WireEnvelope =
            serde_json::from_str(&serde_json::to_string(&launch_env).unwrap()).unwrap();
        match launch_dec.event {
            EcosystemEvent::LaunchApp { package_name, target, .. } => {
                assert_eq!(package_name, "com.google.android.youtube");
                assert_eq!(target.as_deref(), Some("phone"));
            }
            other => panic!("expected LaunchApp, got {:?}", other),
        }
    }
}
