use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

/// Shared tagged-union wire protocol matching `/proto/events.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireEnvelope {
    pub device_id: String,
    pub timestamp: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    #[serde(flatten)]
    pub event: EcosystemEvent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum EcosystemEvent {
    #[serde(rename = "mouse_move")]
    MouseMove { dx: f32, dy: f32 },

    #[serde(rename = "mouse_click")]
    MouseClick { button: String, state: String },

    #[serde(rename = "mouse_scroll")]
    MouseScroll {
        #[serde(default)]
        dx: f32,
        dy: f32,
    },

    #[serde(rename = "text_input")]
    TextInput { text: String },

    #[serde(rename = "clipboard_sync")]
    ClipboardSync {
        #[serde(default = "default_mime_type")]
        mime_type: String,
        payload: String,
    },

    #[serde(rename = "key_action")]
    KeyAction { key: String },

    #[serde(rename = "discovery_beacon")]
    DiscoveryBeacon {
        device_name: String,
        device_type: String,
        ip: String,
        port: u16,
        fingerprint: String,
    },

    #[serde(rename = "auth_challenge")]
    AuthChallenge {
        nonce: String,
        ephemeral_pubkey: String,
        server_pubkey: String,
        server_signature: String,
    },

    #[serde(rename = "key_exchange")]
    KeyExchange {
        ephemeral_pubkey: String,
        client_nonce: String,
    },

    #[serde(rename = "encrypted_frame")]
    EncryptedFrame {
        counter: u64,
        ciphertext: String,
    },

    #[serde(rename = "auth_response")]
    AuthResponse { signature: String },

    #[serde(rename = "auth_result")]
    AuthResult {
        authenticated: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        session_token: Option<String>,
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
    },

    #[serde(rename = "launch_app")]
    LaunchApp {
        package_name: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        app_name: Option<String>,
    },

    #[serde(rename = "ack")]
    Ack {
        ack_seq: u64,
        status: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
}

fn default_mime_type() -> String {
    "text/plain".to_string()
}

fn default_notification_category() -> String {
    "msg".to_string()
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
            seq: None,
            event,
        }
    }

    pub fn with_seq(mut self, seq: u64) -> Self {
        self.seq = Some(seq);
        self
    }
}
