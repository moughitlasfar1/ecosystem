use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::rngs::OsRng;
use rand::{Rng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::secure_channel::server_handshake_transcript;

pub const MAX_PIN_ATTEMPTS: u32 = 5;
pub const GLOBAL_EMERGENCY_PIN_ATTEMPTS: u32 = 20;
pub const PIN_COOLDOWN_SECS: u64 = 30;
pub const DEFAULT_PAIRING_WINDOW_SECS: u64 = 120;
pub const SESSION_TOKEN_TTL_SECS: u64 = 24 * 60 * 60;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FileConsentMode {
    Deny,
    Ask,
    Allow,
}

impl Default for FileConsentMode {
    fn default() -> Self {
        Self::Ask
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct PeerPermissions {
    #[serde(default = "default_true")]
    pub input: bool,
    #[serde(default = "default_true")]
    pub clipboard: bool,
    #[serde(default = "default_true")]
    pub files: bool,
    #[serde(default)]
    pub files_mode: Option<FileConsentMode>,
    #[serde(default = "default_true")]
    pub notifications: bool,
    /// Permission Model v2 (least-privilege defaults: false until explicitly enabled)
    #[serde(default)]
    pub screen: bool,
    #[serde(default)]
    pub camera: bool,
    #[serde(default)]
    pub mic: bool,
    #[serde(default)]
    pub audio: bool,
    #[serde(default)]
    pub storage: bool,
    #[serde(default)]
    pub quick_actions: bool,
}

fn default_true() -> bool {
    true
}

impl Default for PeerPermissions {
    fn default() -> Self {
        Self {
            input: true,
            clipboard: true,
            files: true,
            files_mode: Some(FileConsentMode::Ask),
            notifications: true,
            screen: false,
            camera: false,
            mic: false,
            audio: false,
            storage: false,
            quick_actions: false,
        }
    }
}

impl PeerPermissions {
    pub fn effective_files_mode(&self) -> FileConsentMode {
        if let Some(mode) = self.files_mode {
            mode
        } else if self.files {
            FileConsentMode::Ask
        } else {
            FileConsentMode::Deny
        }
    }

    pub fn default_for_device_type(device_type: &str) -> Self {
        if device_type.eq_ignore_ascii_case("tv") {
            Self {
                input: false,
                clipboard: true,
                files: true,
                files_mode: Some(FileConsentMode::Ask),
                notifications: false,
                screen: false,
                camera: false,
                mic: false,
                audio: false,
                storage: false,
                quick_actions: false,
            }
        } else {
            Self::default()
        }
    }

    /// Maps the 3 Setup Wizard permission presets (`"remote"`, `"everyday"`, `"everything"`)
    /// cleanly onto Permission Model v2 capabilities.
    pub fn from_preset(preset: &str) -> Option<Self> {
        match preset.trim().to_ascii_lowercase().as_str() {
            "remote" => Some(Self {
                input: true,
                clipboard: false,
                files: false,
                files_mode: Some(FileConsentMode::Deny),
                notifications: false,
                screen: false,
                camera: false,
                mic: false,
                audio: false,
                storage: false,
                quick_actions: false,
            }),
            "everyday" => Some(Self {
                input: true,
                clipboard: true,
                files: true,
                files_mode: Some(FileConsentMode::Ask),
                notifications: true,
                screen: false,
                camera: false,
                mic: false,
                audio: false,
                storage: false,
                quick_actions: false,
            }),
            "everything" => Some(Self {
                input: true,
                clipboard: true,
                files: true,
                files_mode: Some(FileConsentMode::Allow),
                notifications: true,
                screen: true,
                camera: true,
                mic: true,
                audio: true,
                storage: true,
                quick_actions: true,
            }),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairedPeer {
    pub device_id: String,
    pub device_name: String,
    pub device_type: String,
    pub public_key: String,
    #[serde(default)]
    pub fingerprint: String,
    pub paired_at: u64,
    #[serde(default)]
    pub permissions: PeerPermissions,
    #[serde(default)]
    pub app_version: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PendingPairInfo {
    pub device_id: String,
    pub device_name: String,
    pub device_type: String,
    pub fingerprint: String,
    pub auth_code: String,
    pub requested_at: u64,
    pub default_permissions: PeerPermissions,
}

struct PendingPairEntry {
    info: PendingPairInfo,
    responder: oneshot::Sender<Option<PeerPermissions>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedIdentity {
    device_id: String,
    signing_key_b64: String,
}

#[derive(Default)]
struct AttemptCounter {
    failed: u32,
    cooldown_until: Option<Instant>,
}

struct PinState {
    active_pin: String,
    pairing_expires_at: Option<Instant>,
    per_key_attempts: HashMap<String, AttemptCounter>,
    global_failed: u32,
    global_cooldown_until: Option<Instant>,
}

struct SessionEntry {
    device_id: String,
    issued_at: Instant,
}

/// Thread-safe per-session token store (retained for compatibility/revocation tracking).
#[derive(Default)]
pub struct SessionTokenStore {
    tokens: Mutex<HashMap<String, SessionEntry>>,
}

impl SessionTokenStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn issue(&self, device_id: &str) -> String {
        let mut raw = [0u8; 32];
        OsRng.fill_bytes(&mut raw);
        let token = hex::encode(raw);
        if let Ok(mut map) = self.tokens.lock() {
            let now = Instant::now();
            map.retain(|_, entry| {
                now.duration_since(entry.issued_at) < Duration::from_secs(SESSION_TOKEN_TTL_SECS)
            });
            map.insert(
                token.clone(),
                SessionEntry {
                    device_id: device_id.to_string(),
                    issued_at: now,
                },
            );
        }
        token
    }

    pub fn validate(&self, candidate: &str) -> Option<String> {
        let map = self.tokens.lock().ok()?;
        let now = Instant::now();
        let cand_bytes = candidate.as_bytes();
        let mut matched: Option<String> = None;
        for (stored, entry) in map.iter() {
            if now.duration_since(entry.issued_at) >= Duration::from_secs(SESSION_TOKEN_TTL_SECS) {
                continue;
            }
            let stored_bytes = stored.as_bytes();
            if stored_bytes.len() == cand_bytes.len()
                && bool::from(stored_bytes.ct_eq(cand_bytes))
            {
                matched = Some(entry.device_id.clone());
            }
        }
        matched
    }

    pub fn revoke(&self, token: &str) {
        if let Ok(mut map) = self.tokens.lock() {
            map.remove(token);
        }
    }

    pub fn revoke_device(&self, device_id: &str) {
        if let Ok(mut map) = self.tokens.lock() {
            map.retain(|_, entry| entry.device_id != device_id);
        }
    }
}

pub struct PairingManager {
    device_id: String,
    signing_key: SigningKey,
    keyring_backend: String,
    pin_state: Mutex<PinState>,
    trusted_peers: Mutex<HashMap<String, PairedPeer>>,
    pending_pairs: Mutex<HashMap<String, PendingPairEntry>>,
    adb_auto_approve_pin: Mutex<Option<(String, Instant)>>,
    require_confirmation: std::sync::atomic::AtomicBool,
    store_path: PathBuf,
}

pub fn sha256_fingerprint_bytes(pubkey_bytes: &[u8]) -> String {
    let digest = Sha256::digest(pubkey_bytes);
    hex::encode(&digest[..8])
}

pub fn sha256_fingerprint_b64(pubkey_b64: &str) -> Option<String> {
    let bytes = BASE64.decode(pubkey_b64).ok()?;
    if bytes.len() != 32 {
        return None;
    }
    Some(sha256_fingerprint_bytes(&bytes))
}

pub fn generate_challenge_nonce() -> [u8; 32] {
    let mut nonce = [0u8; 32];
    OsRng.fill_bytes(&mut nonce);
    nonce
}

pub fn constant_time_str_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    bool::from(ab.ct_eq(bb))
}

pub fn verify_ed25519_signature(
    public_key_b64: &str,
    message: &[u8],
    signature_b64: &str,
) -> Result<VerifyingKey, String> {
    let pk_bytes = BASE64
        .decode(public_key_b64)
        .map_err(|_| "Invalid base64 public_key".to_string())?;
    let pk_arr: [u8; 32] = pk_bytes
        .try_into()
        .map_err(|_| "Ed25519 public_key must be 32 bytes".to_string())?;
    let verifying_key = VerifyingKey::from_bytes(&pk_arr)
        .map_err(|_| "Malformed Ed25519 public_key".to_string())?;

    let sig_bytes = BASE64
        .decode(signature_b64)
        .map_err(|_| "Invalid base64 signature".to_string())?;
    let sig_arr: [u8; 64] = sig_bytes
        .try_into()
        .map_err(|_| "Ed25519 signature must be 64 bytes".to_string())?;
    let signature = Signature::from_bytes(&sig_arr);

    verifying_key
        .verify(message, &signature)
        .map_err(|_| "Ed25519 signature verification failed".to_string())?;

    Ok(verifying_key)
}

fn write_private_file(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        if let Ok(mut file) = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
        {
            let _ = file.write_all(contents.as_bytes());
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
            return;
        }
    }

    let _ = fs::write(path, contents);
}

fn tighten_permissions(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Some(parent) = path.parent() {
            if parent.exists() {
                let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
            }
        }
        if path.exists() {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

impl PairingManager {
    pub fn new() -> Self {
        Self::new_with_options(Self::config_dir(), true)
    }

    pub fn new_in_dir(config_dir: PathBuf) -> Self {
        Self::new_with_options(config_dir, false)
    }

    fn new_with_options(config_dir: PathBuf, use_keyring: bool) -> Self {
        let identity_path = config_dir.join("identity.json");
        let store_path = config_dir.join("paired_peers.json");

        let (device_id, signing_key, keyring_backend) = if use_keyring {
            Self::load_or_create_identity_with_keyring(&identity_path)
        } else {
            let (id, key) = Self::load_or_create_identity(&identity_path);
            (id, key, "file-0600".to_string())
        };
        tighten_permissions(&store_path);
        let pin = Self::generate_random_pin();
        let mut loaded = Self::load_peers(&store_path);
        for peer in loaded.values_mut() {
            if peer.fingerprint.is_empty() {
                peer.fingerprint = sha256_fingerprint_b64(&peer.public_key).unwrap_or_default();
            }
        }

        println!(
            "[Ecosystem][Identity] Stable PC ID: {} (fp: {}, keyring: {}, trusted peers: {}, pairing: OFF)",
            device_id,
            sha256_fingerprint_bytes(signing_key.verifying_key().as_bytes()),
            keyring_backend,
            loaded.len()
        );

        Self {
            device_id,
            signing_key,
            keyring_backend,
            pin_state: Mutex::new(PinState {
                active_pin: pin,
                pairing_expires_at: None,
                per_key_attempts: HashMap::new(),
                global_failed: 0,
                global_cooldown_until: None,
            }),
            trusted_peers: Mutex::new(loaded),
            pending_pairs: Mutex::new(HashMap::new()),
            adb_auto_approve_pin: Mutex::new(None),
            require_confirmation: std::sync::atomic::AtomicBool::new(true),
            store_path,
        }
    }

    pub fn keyring_backend(&self) -> String {
        self.keyring_backend.clone()
    }

    fn load_or_create_identity_with_keyring(path: &Path) -> (String, SigningKey, String) {
        #[cfg(target_os = "linux")]
        {
            // 1. Try loading directly from FreeDesktop Secret Service / KDE KWallet via `secret-tool`.
            if let Ok(out) = std::process::Command::new("secret-tool")
                .args(["lookup", "service", "ecosystem-pc", "key", "ed25519_identity"])
                .output()
            {
                if out.status.success() {
                    let raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if let Ok(stored) = serde_json::from_str::<PersistedIdentity>(&raw) {
                        if let Ok(seed) = BASE64.decode(&stored.signing_key_b64) {
                            if let Ok(arr) = <[u8; 32]>::try_from(seed.as_slice()) {
                                return (
                                    stored.device_id,
                                    SigningKey::from_bytes(&arr),
                                    "kwallet/secret-service".to_string(),
                                );
                            }
                        }
                    }
                }
            }

            // 2. Load/create from 0600 file, then seal into KWallet / Secret Service and verify round-trip.
            let (device_id, signing_key) = Self::load_or_create_identity(&path.to_path_buf());
            let persisted = PersistedIdentity {
                device_id: device_id.clone(),
                signing_key_b64: BASE64.encode(signing_key.to_bytes()),
            };
            if let Ok(json) = serde_json::to_string(&persisted) {
                if let Ok(mut child) = std::process::Command::new("secret-tool")
                    .args([
                        "store",
                        "--label=Ecosystem PC Ed25519 Identity",
                        "service",
                        "ecosystem-pc",
                        "key",
                        "ed25519_identity",
                    ])
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                {
                    if let Some(mut stdin) = child.stdin.take() {
                        let _ = stdin.write_all(json.as_bytes());
                    }
                    if child.wait().map(|s| s.success()).unwrap_or(false) {
                        return (device_id, signing_key, "kwallet/secret-service".to_string());
                    }
                }
            }
            return (device_id, signing_key, "file-0600".to_string());
        }
        #[cfg(not(target_os = "linux"))]
        {
            let (id, key) = Self::load_or_create_identity(&path.to_path_buf());
            (id, key, "file-0600".to_string())
        }
    }

    pub fn set_require_confirmation(&self, required: bool) {
        self.require_confirmation
            .store(required, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn requires_confirmation(&self) -> bool {
        self.require_confirmation
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    fn config_dir() -> PathBuf {
        let base = std::env::var("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|_| std::env::var("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_else(|_| PathBuf::from("."));
        base.join("ecosystem-pc")
    }

    fn load_or_create_identity(path: &PathBuf) -> (String, SigningKey) {
        tighten_permissions(path);
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(saved) = serde_json::from_str::<PersistedIdentity>(&raw) {
                if let Ok(bytes) = BASE64.decode(&saved.signing_key_b64) {
                    if bytes.len() == 32 {
                        let mut arr = [0u8; 32];
                        arr.copy_from_slice(&bytes);
                        return (saved.device_id, SigningKey::from_bytes(&arr));
                    }
                }
            }
        }

        let mut rng = OsRng;
        let signing_key = SigningKey::generate(&mut rng);
        let device_id = format!("pc-{}", Uuid::new_v4());
        let saved = PersistedIdentity {
            device_id: device_id.clone(),
            signing_key_b64: BASE64.encode(signing_key.to_bytes()),
        };

        if let Ok(json) = serde_json::to_string_pretty(&saved) {
            write_private_file(path, &json);
        }

        (device_id, signing_key)
    }

    fn load_peers(path: &PathBuf) -> HashMap<String, PairedPeer> {
        fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str::<HashMap<String, PairedPeer>>(&raw).ok())
            .unwrap_or_default()
    }

    fn save_peers(&self, peers: &HashMap<String, PairedPeer>) {
        if let Ok(json) = serde_json::to_string_pretty(peers) {
            write_private_file(&self.store_path, &json);
        }
    }

    fn generate_random_pin() -> String {
        let mut rng = OsRng;
        let code: u32 = rng.gen_range(0..1_000_000);
        format!("{:06}", code)
    }

    pub fn device_id(&self) -> String {
        self.device_id.clone()
    }

    pub fn public_key_bytes(&self) -> [u8; 32] {
        *self.signing_key.verifying_key().as_bytes()
    }

    pub fn public_key_b64(&self) -> String {
        BASE64.encode(self.public_key_bytes())
    }

    pub fn fingerprint(&self) -> String {
        sha256_fingerprint_bytes(&self.public_key_bytes())
    }

    /// Signs the server handshake transcript (+ optional v1.1 `server_hello_hash`) with Ed25519.
    pub fn sign_server_handshake(
        &self,
        server_nonce: &[u8; 32],
        server_ephemeral_pub: &[u8; 32],
        server_hello_hash: Option<&[u8; 32]>,
    ) -> String {
        let transcript = server_handshake_transcript(
            &self.device_id,
            server_nonce,
            server_ephemeral_pub,
            server_hello_hash,
        );
        let sig = self.signing_key.sign(&transcript);
        BASE64.encode(sig.to_bytes())
    }

    pub fn enable_pairing_mode(&self, duration_secs: u64) -> String {
        let next = Self::generate_random_pin();
        if let Ok(mut state) = self.pin_state.lock() {
            state.active_pin = next.clone();
            state.pairing_expires_at = Some(Instant::now() + Duration::from_secs(duration_secs));
            state.per_key_attempts.clear();
            state.global_failed = 0;
            state.global_cooldown_until = None;
        }
        next
    }

    pub fn disable_pairing_mode(&self) {
        if let Ok(mut state) = self.pin_state.lock() {
            state.pairing_expires_at = None;
            state.active_pin = Self::generate_random_pin();
            state.per_key_attempts.clear();
            state.global_failed = 0;
        }
    }

    pub fn pairing_remaining_secs(&self) -> u64 {
        let Ok(mut state) = self.pin_state.lock() else {
            return 0;
        };
        match state.pairing_expires_at {
            Some(exp) => {
                let now = Instant::now();
                if now < exp {
                    (exp - now).as_secs().max(1)
                } else {
                    state.pairing_expires_at = None;
                    0
                }
            }
            None => 0,
        }
    }

    pub fn is_pairing_open(&self) -> bool {
        self.pairing_remaining_secs() > 0
    }

    pub fn current_pin(&self) -> Option<String> {
        if !self.is_pairing_open() {
            return None;
        }
        self.pin_state.lock().ok().map(|s| s.active_pin.clone())
    }

    pub fn rotate_pin(&self) -> String {
        self.enable_pairing_mode(DEFAULT_PAIRING_WINDOW_SECS)
    }

    pub fn verify_trusted_peer_signature(
        &self,
        device_id: &str,
        channel_binding: &[u8],
        signature_b64: &str,
    ) -> Result<PairedPeer, String> {
        let peer = self
            .trusted_peers
            .lock()
            .ok()
            .and_then(|peers| peers.get(device_id).cloned())
            .ok_or_else(|| "Peer is not paired".to_string())?;

        verify_ed25519_signature(&peer.public_key, channel_binding, signature_b64)?;
        Ok(peer)
    }

    /// Validates pairing window, Ed25519 proof-of-possession over `channel_binding`,
    /// and constant-time 6-digit PIN with per-IP & per-device rate limiting plus a global brake.
    pub fn validate_pair_credentials(
        &self,
        pin: &str,
        public_key: &str,
        signature: &str,
        channel_binding: &[u8],
        source_ip: &str,
        source_device_id: &str,
    ) -> Result<String, String> {
        let vk = verify_ed25519_signature(public_key, channel_binding, signature)
            .map_err(|e| format!("Proof-of-possession failed: {}", e))?;
        let fingerprint = sha256_fingerprint_bytes(vk.as_bytes());

        let mut pin_state = self
            .pin_state
            .lock()
            .map_err(|_| "Pairing state lock poisoned".to_string())?;

        let now = Instant::now();
        let window_open = pin_state
            .pairing_expires_at
            .map(|exp| now < exp)
            .unwrap_or(false);
        if !window_open {
            pin_state.pairing_expires_at = None;
            return Err("Pairing mode is closed — enable Pairing Mode on PC first".to_string());
        }

        // Global emergency brake
        if let Some(until) = pin_state.global_cooldown_until {
            if now < until {
                let rem = (until - now).as_secs().max(1);
                return Err(format!(
                    "Pairing temporarily locked (global rate limit) — retry in {}s",
                    rem
                ));
            }
            pin_state.global_cooldown_until = None;
            pin_state.global_failed = 0;
        }

        // Per-IP and per-device cooldown checks (prevents one bad actor from blocking others)
        let ip_key = format!("ip:{}", source_ip);
        let dev_key = format!("dev:{}", source_device_id);
        for key in [&ip_key, &dev_key] {
            if let Some(entry) = pin_state.per_key_attempts.get_mut(key) {
                if let Some(until) = entry.cooldown_until {
                    if now < until {
                        let rem = (until - now).as_secs().max(1);
                        return Err(format!(
                            "Too many failed PIN attempts from this device — retry in {}s",
                            rem
                        ));
                    }
                    entry.cooldown_until = None;
                    entry.failed = 0;
                }
            }
        }

        if !constant_time_str_eq(pin, &pin_state.active_pin) {
            pin_state.global_failed += 1;
            let mut tripped_local = false;
            for key in [ip_key, dev_key] {
                let entry = pin_state.per_key_attempts.entry(key).or_default();
                entry.failed += 1;
                if entry.failed >= MAX_PIN_ATTEMPTS {
                    entry.failed = 0;
                    entry.cooldown_until = Some(now + Duration::from_secs(PIN_COOLDOWN_SECS));
                    tripped_local = true;
                }
            }
            if pin_state.global_failed >= GLOBAL_EMERGENCY_PIN_ATTEMPTS {
                pin_state.active_pin = Self::generate_random_pin();
                pin_state.global_failed = 0;
                pin_state.global_cooldown_until =
                    Some(now + Duration::from_secs(PIN_COOLDOWN_SECS));
                return Err(format!(
                    "Too many failed PIN attempts. PIN rotated — retry in {}s",
                    PIN_COOLDOWN_SECS
                ));
            }
            if tripped_local {
                return Err(format!(
                    "Too many failed PIN attempts from this device — retry in {}s",
                    PIN_COOLDOWN_SECS
                ));
            }
            return Err("Invalid 6-digit pairing PIN".to_string());
        }

        // Valid PIN: rotate immediately and reset counters for this peer
        pin_state.active_pin = Self::generate_random_pin();
        pin_state.per_key_attempts.remove(&ip_key);
        pin_state.per_key_attempts.remove(&dev_key);
        pin_state.global_failed = 0;

        Ok(fingerprint)
    }

    pub fn arm_one_shot_tv_auto_approve(&self, pin: &str) {
        if let Ok(mut guard) = self.adb_auto_approve_pin.lock() {
            *guard = Some((pin.to_string(), Instant::now() + Duration::from_secs(30)));
        }
    }

    pub fn consume_one_shot_tv_auto_approve(&self, pin: &str, device_type: &str) -> bool {
        if !device_type.eq_ignore_ascii_case("tv") {
            return false;
        }
        let Ok(mut guard) = self.adb_auto_approve_pin.lock() else {
            return false;
        };
        let Some((expected_pin, expires_at)) = guard.as_ref() else {
            return false;
        };
        if Instant::now() > *expires_at {
            *guard = None;
            return false;
        }
        if constant_time_str_eq(pin, expected_pin) {
            *guard = None;
            return true;
        }
        false
    }

    pub fn request_user_approval(
        &self,
        device_id: String,
        device_name: String,
        device_type: String,
        fingerprint: String,
        auth_code: String,
        timestamp: u64,
    ) -> oneshot::Receiver<Option<PeerPermissions>> {
        let default_perms = PeerPermissions::default_for_device_type(&device_type);
        let (tx, rx) = oneshot::channel();
        if !self.requires_confirmation() {
            let _ = tx.send(Some(default_perms));
            return rx;
        }
        let info = PendingPairInfo {
            device_id: device_id.clone(),
            device_name,
            device_type,
            fingerprint,
            auth_code,
            requested_at: timestamp,
            default_permissions: default_perms,
        };
        if let Ok(mut pending) = self.pending_pairs.lock() {
            pending.insert(
                device_id,
                PendingPairEntry {
                    info,
                    responder: tx,
                },
            );
        }
        rx
    }

    pub fn list_pending_pairs(&self) -> Vec<PendingPairInfo> {
        self.pending_pairs
            .lock()
            .map(|m| m.values().map(|e| e.info.clone()).collect())
            .unwrap_or_default()
    }

    pub fn resolve_pending_pair(
        &self,
        device_id: &str,
        approved: bool,
        permissions: Option<PeerPermissions>,
    ) -> bool {
        let entry = self
            .pending_pairs
            .lock()
            .ok()
            .and_then(|mut m| m.remove(device_id));
        if let Some(entry) = entry {
            let decision = if approved {
                Some(permissions.unwrap_or(entry.info.default_permissions))
            } else {
                None
            };
            let _ = entry.responder.send(decision);
            return true;
        }
        false
    }

    pub fn cancel_pending_pair(&self, device_id: &str) {
        if let Ok(mut m) = self.pending_pairs.lock() {
            m.remove(device_id);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn commit_paired_peer(
        &self,
        device_id: String,
        device_name: String,
        device_type: String,
        public_key: String,
        fingerprint: String,
        timestamp: u64,
        permissions: PeerPermissions,
        app_version: Option<String>,
    ) -> PairedPeer {
        self.disable_pairing_mode();

        let peer = PairedPeer {
            device_id: device_id.clone(),
            device_name,
            device_type,
            public_key,
            fingerprint,
            paired_at: timestamp,
            permissions,
            app_version,
        };

        if let Ok(mut peers) = self.trusted_peers.lock() {
            peers.insert(device_id, peer.clone());
            self.save_peers(&peers);
        }

        peer
    }

    pub fn config_dir_path(&self) -> PathBuf {
        self.store_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    pub fn admit_circle_peer(
        &self,
        device_id: String,
        device_name: String,
        device_type: String,
        public_key: String,
        timestamp: u64,
        app_version: Option<String>,
    ) -> PairedPeer {
        if let Ok(mut peers) = self.trusted_peers.lock() {
            if let Some(existing) = peers.get_mut(&device_id) {
                if existing.public_key == public_key {
                    let mut changed = false;
                    if app_version.is_some() && existing.app_version != app_version {
                        existing.app_version = app_version;
                        changed = true;
                    }
                    let cloned = existing.clone();
                    if changed {
                        self.save_peers(&peers);
                    }
                    return cloned;
                }
            }
            let fingerprint = sha256_fingerprint_b64(&public_key).unwrap_or_default();
            let peer = PairedPeer {
                device_id: device_id.clone(),
                device_name,
                device_type: device_type.clone(),
                public_key,
                fingerprint,
                paired_at: timestamp,
                permissions: PeerPermissions::default_for_device_type(&device_type),
                app_version,
            };
            peers.insert(device_id, peer.clone());
            self.save_peers(&peers);
            return peer;
        }
        let fingerprint = sha256_fingerprint_b64(&public_key).unwrap_or_default();
        PairedPeer {
            device_id,
            device_name,
            device_type: device_type.clone(),
            public_key,
            fingerprint,
            paired_at: timestamp,
            permissions: PeerPermissions::default_for_device_type(&device_type),
            app_version,
        }
    }

    pub fn update_peer_app_version(&self, device_id: &str, app_version: Option<String>) {
        if app_version.is_none() {
            return;
        }
        if let Ok(mut peers) = self.trusted_peers.lock() {
            if let Some(peer) = peers.get_mut(device_id) {
                if peer.app_version != app_version {
                    peer.app_version = app_version;
                    self.save_peers(&peers);
                }
            }
        }
    }

    pub fn revoke_peer(&self, device_id: &str) -> bool {
        if let Ok(mut peers) = self.trusted_peers.lock() {
            let removed = peers.remove(device_id).is_some();
            if removed {
                self.save_peers(&peers);
                println!("[Ecosystem][Security] Revoked paired peer: {}", device_id);
            }
            return removed;
        }
        false
    }

    pub fn update_peer_permissions(
        &self,
        device_id: &str,
        permissions: PeerPermissions,
    ) -> Option<PairedPeer> {
        let mut peers = self.trusted_peers.lock().ok()?;
        let peer = peers.get_mut(device_id)?;
        peer.permissions = permissions;
        let updated = peer.clone();
        self.save_peers(&peers);
        Some(updated)
    }

    pub fn peer_permissions(&self, device_id: &str) -> Option<PeerPermissions> {
        self.trusted_peers
            .lock()
            .ok()
            .and_then(|peers| peers.get(device_id).map(|p| p.permissions))
    }

    pub fn peer_display_name(&self, device_id: &str) -> String {
        self.trusted_peers
            .lock()
            .ok()
            .and_then(|peers| {
                peers
                    .get(device_id)
                    .map(|p| p.device_name.trim().to_string())
                    .filter(|n| !n.is_empty())
            })
            .unwrap_or_else(|| device_id.to_string())
    }

    pub fn is_trusted(&self, device_id: &str) -> bool {
        self.trusted_peers
            .lock()
            .map(|peers| peers.contains_key(device_id))
            .unwrap_or(false)
    }

    pub fn has_tv_mic_permission(&self) -> bool {
        self.trusted_peers
            .lock()
            .map(|peers| {
                peers
                    .values()
                    .any(|p| p.device_type.eq_ignore_ascii_case("tv") && p.permissions.mic)
            })
            .unwrap_or(false)
    }

    pub fn list_peers(&self) -> Vec<PairedPeer> {
        self.trusted_peers
            .lock()
            .map(|peers| peers.values().cloned().collect())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::Signer;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("eco-test-{}-{}", label, Uuid::new_v4()));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn identity_file_has_strict_0600_permissions_and_pairing_off_by_default() {
        let dir = temp_dir("perms");
        let mgr = PairingManager::new_in_dir(dir.clone());
        let fp = mgr.fingerprint();
        assert_eq!(fp.len(), 16);
        assert!(fp.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(Some(fp), sha256_fingerprint_b64(&mgr.public_key_b64()));
        assert!(!mgr.is_pairing_open());
        assert!(mgr.current_pin().is_none());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let meta = fs::metadata(dir.join("identity.json")).expect("identity.json created");
            assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn per_ip_pin_lockout_does_not_block_legitimate_peer() {
        let dir = temp_dir("per-ip");
        let mgr = PairingManager::new_in_dir(dir.clone());
        let pin = mgr.enable_pairing_mode(120);
        let binding = generate_challenge_nonce();

        let bad_key = SigningKey::generate(&mut OsRng);
        let bad_pub = BASE64.encode(bad_key.verifying_key().to_bytes());
        let bad_sig = BASE64.encode(bad_key.sign(&binding).to_bytes());
        let wrong_pin = if pin == "000000" { "111111" } else { "000000" };

        // Attacker exhausts 5 attempts from 192.168.1.99
        for _ in 0..MAX_PIN_ATTEMPTS {
            let err = mgr.validate_pair_credentials(
                wrong_pin, &bad_pub, &bad_sig, &binding, "192.168.1.99", "attacker",
            );
            assert!(err.is_err());
        }
        // Attacker is now locked out even with the right PIN
        assert!(mgr
            .validate_pair_credentials(&pin, &bad_pub, &bad_sig, &binding, "192.168.1.99", "attacker")
            .unwrap_err()
            .contains("Too many failed PIN attempts"));

        // Legitimate phone on 192.168.1.10 can STILL pair cleanly!
        let good_key = SigningKey::generate(&mut OsRng);
        let good_pub = BASE64.encode(good_key.verifying_key().to_bytes());
        let good_sig = BASE64.encode(good_key.sign(&binding).to_bytes());
        let fp = mgr
            .validate_pair_credentials(&pin, &good_pub, &good_sig, &binding, "192.168.1.10", "pixel-1")
            .expect("legitimate peer must not be blocked by attacker's IP lockout");
        assert_eq!(fp.len(), 16);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn permission_model_v2_defaults_sensitive_caps_to_deny_and_files_to_ask() {
        let phone = PeerPermissions::default_for_device_type("phone");
        assert_eq!(phone.effective_files_mode(), FileConsentMode::Ask);
        assert!(!phone.screen);
        assert!(!phone.camera);
        assert!(!phone.mic);
        assert!(!phone.audio);
        assert!(!phone.storage);
        assert!(!phone.quick_actions);

        let tv = PeerPermissions::default_for_device_type("tv");
        assert_eq!(tv.effective_files_mode(), FileConsentMode::Ask);
        assert!(!tv.input);
        assert!(!tv.screen);
        assert!(!tv.camera);
        assert!(!tv.mic);
        assert!(!tv.audio);
        assert!(!tv.storage);
        assert!(!tv.quick_actions);
    }

    #[test]
    fn permission_presets_map_cleanly_onto_v2_capabilities() {
        let remote = PeerPermissions::from_preset("remote").expect("remote preset");
        assert!(remote.input);
        assert!(!remote.clipboard);
        assert!(!remote.files);
        assert_eq!(remote.effective_files_mode(), FileConsentMode::Deny);
        assert!(!remote.notifications);
        assert!(!remote.screen);

        let everyday = PeerPermissions::from_preset("EVERYDAY").expect("everyday preset");
        assert!(everyday.input);
        assert!(everyday.clipboard);
        assert!(everyday.files);
        assert_eq!(everyday.effective_files_mode(), FileConsentMode::Ask);
        assert!(everyday.notifications);
        assert!(!everyday.screen);
        assert!(!everyday.camera);

        let everything = PeerPermissions::from_preset("everything").expect("everything preset");
        assert!(everything.input);
        assert!(everything.clipboard);
        assert!(everything.files);
        assert_eq!(everything.effective_files_mode(), FileConsentMode::Allow);
        assert!(everything.notifications);
        assert!(everything.screen);
        assert!(everything.camera);
        assert!(everything.mic);
        assert!(everything.audio);
        assert!(everything.storage);
        assert!(everything.quick_actions);

        assert!(PeerPermissions::from_preset("unknown").is_none());
    }

    #[test]
    fn one_shot_tv_auto_approve_enforces_type_pin_expiry_and_single_use() {
        let dir = std::env::temp_dir().join(format!("eco-pair-test-{}", uuid::Uuid::new_v4()));
        let mgr = PairingManager::new_in_dir(dir.clone());

        mgr.arm_one_shot_tv_auto_approve("123456");
        // Non-TV rejected and does not consume the slot
        assert!(!mgr.consume_one_shot_tv_auto_approve("123456", "phone"));
        // Wrong PIN rejected and does not consume the slot
        assert!(!mgr.consume_one_shot_tv_auto_approve("000000", "tv"));
        // Correct TV + PIN succeeds once
        assert!(mgr.consume_one_shot_tv_auto_approve("123456", "tv"));
        // Second use fails (consumed)
        assert!(!mgr.consume_one_shot_tv_auto_approve("123456", "tv"));

        // Expired entry rejected and cleared
        if let Ok(mut guard) = mgr.adb_auto_approve_pin.lock() {
            *guard = Some((
                "654321".to_string(),
                Instant::now() - Duration::from_secs(1),
            ));
        }
        assert!(!mgr.consume_one_shot_tv_auto_approve("654321", "tv"));
        let _ = fs::remove_dir_all(&dir);
    }
}
