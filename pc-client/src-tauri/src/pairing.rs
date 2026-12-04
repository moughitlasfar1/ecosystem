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
pub const PIN_COOLDOWN_SECS: u64 = 30;
pub const DEFAULT_PAIRING_WINDOW_SECS: u64 = 120;
pub const SESSION_TOKEN_TTL_SECS: u64 = 24 * 60 * 60;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct PeerPermissions {
    #[serde(default = "default_true")]
    pub input: bool,
    #[serde(default = "default_true")]
    pub clipboard: bool,
    #[serde(default = "default_true")]
    pub files: bool,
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
        }
    }
}

impl PeerPermissions {
    pub fn default_for_device_type(device_type: &str) -> Self {
        if device_type.eq_ignore_ascii_case("tv") {
            // Least privilege: Android TV does not need keyboard/mouse injection into the PC by default
            Self {
                input: false,
                clipboard: true,
                files: true,
            }
        } else {
            Self::default()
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
}

#[derive(Debug, Clone, Serialize)]
pub struct PendingPairInfo {
    pub device_id: String,
    pub device_name: String,
    pub device_type: String,
    pub fingerprint: String,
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

struct PinState {
    active_pin: String,
    pairing_expires_at: Option<Instant>,
    failed_attempts: u32,
    cooldown_until: Option<Instant>,
}

struct SessionEntry {
    device_id: String,
    issued_at: Instant,
}

/// Thread-safe per-session Bearer token store gating HTTP `:8901` file endpoints.
/// Tokens are issued only after Ed25519 authentication or verified PIN pairing,
/// and revoked immediately on disconnect or peer revocation.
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

    /// Immediately revokes all active `:8901` Bearer tokens issued to `device_id`.
    pub fn revoke_device(&self, device_id: &str) {
        if let Ok(mut map) = self.tokens.lock() {
            map.retain(|_, entry| entry.device_id != device_id);
        }
    }
}

pub struct PairingManager {
    device_id: String,
    signing_key: SigningKey,
    pin_state: Mutex<PinState>,
    trusted_peers: Mutex<HashMap<String, PairedPeer>>,
    pending_pairs: Mutex<HashMap<String, PendingPairEntry>>,
    require_confirmation: std::sync::atomic::AtomicBool,
    store_path: PathBuf,
}

/// Computes a 16-hex-char SHA-256 fingerprint over raw Ed25519 public key bytes.
pub fn sha256_fingerprint_bytes(pubkey_bytes: &[u8]) -> String {
    let digest = Sha256::digest(pubkey_bytes);
    hex::encode(&digest[..8])
}

/// Computes a 16-hex-char SHA-256 fingerprint from a Base64-encoded 32-byte Ed25519 public key.
pub fn sha256_fingerprint_b64(pubkey_b64: &str) -> Option<String> {
    let bytes = BASE64.decode(pubkey_b64).ok()?;
    if bytes.len() != 32 {
        return None;
    }
    Some(sha256_fingerprint_bytes(&bytes))
}

/// Generates a fresh 32-byte cryptographically random challenge nonce.
pub fn generate_challenge_nonce() -> [u8; 32] {
    let mut nonce = [0u8; 32];
    OsRng.fill_bytes(&mut nonce);
    nonce
}

/// Constant-time string comparison.
pub fn constant_time_str_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    bool::from(ab.ct_eq(bb))
}

/// Verifies a Base64-encoded Ed25519 signature over `message` against a Base64-encoded 32-byte public key.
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
        Self::new_in_dir(Self::config_dir())
    }

    pub fn new_in_dir(config_dir: PathBuf) -> Self {
        let identity_path = config_dir.join("identity.json");
        let store_path = config_dir.join("paired_peers.json");

        let (device_id, signing_key) = Self::load_or_create_identity(&identity_path);
        tighten_permissions(&store_path);
        let pin = Self::generate_random_pin();
        let mut loaded = Self::load_peers(&store_path);
        for peer in loaded.values_mut() {
            if peer.fingerprint.is_empty() {
                peer.fingerprint = sha256_fingerprint_b64(&peer.public_key).unwrap_or_default();
            }
        }

        println!(
            "[Ecosystem][Identity] Stable PC ID: {} (fp: {}, trusted peers: {}, pairing: OFF)",
            device_id,
            sha256_fingerprint_bytes(signing_key.verifying_key().as_bytes()),
            loaded.len()
        );

        Self {
            device_id,
            signing_key,
            pin_state: Mutex::new(PinState {
                active_pin: pin,
                // Pairing mode is OFF by default; user explicitly enables a 2-minute window
                pairing_expires_at: None,
                failed_attempts: 0,
                cooldown_until: None,
            }),
            trusted_peers: Mutex::new(loaded),
            pending_pairs: Mutex::new(HashMap::new()),
            require_confirmation: std::sync::atomic::AtomicBool::new(true),
            store_path,
        }
    }

    /// Disables interactive confirmation modal (for automated headless tests).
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

    /// Signs the server handshake transcript with the PC's long-term Ed25519 key (mutual auth).
    pub fn sign_server_handshake(
        &self,
        server_nonce: &[u8; 32],
        server_ephemeral_pub: &[u8; 32],
    ) -> String {
        let transcript =
            server_handshake_transcript(&self.device_id, server_nonce, server_ephemeral_pub);
        let sig = self.signing_key.sign(&transcript);
        BASE64.encode(sig.to_bytes())
    }

    /// Opens pairing mode for `duration_secs` (default 120s) with a fresh 6-digit PIN.
    pub fn enable_pairing_mode(&self, duration_secs: u64) -> String {
        let next = Self::generate_random_pin();
        if let Ok(mut state) = self.pin_state.lock() {
            state.active_pin = next.clone();
            state.pairing_expires_at = Some(Instant::now() + Duration::from_secs(duration_secs));
            state.failed_attempts = 0;
            state.cooldown_until = None;
        }
        next
    }

    pub fn disable_pairing_mode(&self) {
        if let Ok(mut state) = self.pin_state.lock() {
            state.pairing_expires_at = None;
            state.active_pin = Self::generate_random_pin();
            state.failed_attempts = 0;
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

    /// Authenticates an already-paired peer by verifying an Ed25519 signature over `channel_binding`
    /// using the peer's stored public key.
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
    /// and constant-time 6-digit PIN with 5-attempt lockout + 30s cooldown.
    /// Does NOT persist the peer yet — caller must complete interactive user approval first
    /// (via `request_user_approval`) and then call `commit_paired_peer`.
    pub fn validate_pair_credentials(
        &self,
        pin: &str,
        public_key: &str,
        signature: &str,
        channel_binding: &[u8],
    ) -> Result<String, String> {
        // Proof-of-possession over the channel_binding transcript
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

        if let Some(until) = pin_state.cooldown_until {
            if now < until {
                let rem = (until - now).as_secs().max(1);
                return Err(format!(
                    "Too many failed PIN attempts. PIN rotated — retry in {}s",
                    rem
                ));
            }
            pin_state.cooldown_until = None;
            pin_state.failed_attempts = 0;
        }

        if !constant_time_str_eq(pin, &pin_state.active_pin) {
            pin_state.failed_attempts += 1;
            if pin_state.failed_attempts >= MAX_PIN_ATTEMPTS {
                pin_state.active_pin = Self::generate_random_pin();
                pin_state.failed_attempts = 0;
                pin_state.cooldown_until = Some(now + Duration::from_secs(PIN_COOLDOWN_SECS));
                return Err(format!(
                    "Too many failed PIN attempts. PIN rotated — retry in {}s",
                    PIN_COOLDOWN_SECS
                ));
            }
            return Err("Invalid 6-digit pairing PIN".to_string());
        }

        // Valid PIN: rotate immediately, close window after pairing commits, reset failure counter
        pin_state.active_pin = Self::generate_random_pin();
        pin_state.failed_attempts = 0;
        pin_state.cooldown_until = None;

        Ok(fingerprint)
    }

    /// Registers a pending interactive approval prompt ("Pair <device_name>? Fingerprint <fp>").
    pub fn request_user_approval(
        &self,
        device_id: String,
        device_name: String,
        device_type: String,
        fingerprint: String,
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

    pub fn commit_paired_peer(
        &self,
        device_id: String,
        device_name: String,
        device_type: String,
        public_key: String,
        fingerprint: String,
        timestamp: u64,
        permissions: PeerPermissions,
    ) -> PairedPeer {
        // Close pairing window automatically once a new peer is approved
        self.disable_pairing_mode();

        let peer = PairedPeer {
            device_id: device_id.clone(),
            device_name,
            device_type,
            public_key,
            fingerprint,
            paired_at: timestamp,
            permissions,
        };

        if let Ok(mut peers) = self.trusted_peers.lock() {
            peers.insert(device_id, peer.clone());
            self.save_peers(&peers);
        }

        peer
    }

    /// Removes a paired device permanently from disk and memory.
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

    /// Updates granular per-device permissions (`input`, `clipboard`, `files`).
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

    pub fn is_trusted(&self, device_id: &str) -> bool {
        self.trusted_peers
            .lock()
            .map(|peers| peers.contains_key(device_id))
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
    fn pair_rejected_when_window_closed_and_requires_pop_when_open() {
        let dir = temp_dir("pop");
        let mgr = PairingManager::new_in_dir(dir.clone());
        let channel_binding = generate_challenge_nonce();

        let client_key = SigningKey::generate(&mut OsRng);
        let pub_b64 = BASE64.encode(client_key.verifying_key().to_bytes());
        let good_sig = BASE64.encode(client_key.sign(&channel_binding).to_bytes());

        // Pairing mode is OFF by default -> rejected
        let closed_err =
            mgr.validate_pair_credentials("123456", &pub_b64, &good_sig, &channel_binding);
        assert!(closed_err.unwrap_err().contains("Pairing mode is closed"));

        // Enable 2-minute window
        let pin = mgr.enable_pairing_mode(120);
        assert!(mgr.is_pairing_open());

        // Signature over wrong transcript must fail even with right PIN
        let wrong_sig = BASE64.encode(client_key.sign(b"different-channel").to_bytes());
        assert!(mgr
            .validate_pair_credentials(&pin, &pub_b64, &wrong_sig, &channel_binding)
            .is_err());

        // Valid signature + valid PIN passes credential validation
        let fp = mgr
            .validate_pair_credentials(&pin, &pub_b64, &good_sig, &channel_binding)
            .unwrap();
        let peer = mgr.commit_paired_peer(
            "phone-1".into(),
            "Pixel".into(),
            "phone".into(),
            pub_b64,
            fp,
            2,
            PeerPermissions {
                input: true,
                clipboard: false,
                files: true,
            },
        );
        assert!(mgr.is_trusted("phone-1"));
        assert!(!mgr.is_pairing_open()); // Window closes automatically after pair
        assert!(!peer.permissions.clipboard);

        // Revoking peer immediately removes trust
        assert!(mgr.revoke_peer("phone-1"));
        assert!(!mgr.is_trusted("phone-1"));
        assert!(mgr
            .verify_trusted_peer_signature("phone-1", &channel_binding, &good_sig)
            .is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pin_rotates_and_locks_out_after_five_failures() {
        let dir = temp_dir("lockout");
        let mgr = PairingManager::new_in_dir(dir.clone());
        let initial_pin = mgr.enable_pairing_mode(120);
        let bad_pin = if initial_pin == "000000" {
            "111111"
        } else {
            "000000"
        };

        let client_key = SigningKey::generate(&mut OsRng);
        let pub_b64 = BASE64.encode(client_key.verifying_key().to_bytes());
        let bind = generate_challenge_nonce();
        let sig = BASE64.encode(client_key.sign(&bind).to_bytes());

        for i in 1..=MAX_PIN_ATTEMPTS {
            let res = mgr.validate_pair_credentials(bad_pin, &pub_b64, &sig, &bind);
            assert!(res.is_err());
            if i == MAX_PIN_ATTEMPTS {
                assert!(res.unwrap_err().contains("Too many failed PIN attempts"));
            }
        }

        let rotated_pin = mgr.current_pin().unwrap();
        let during_cooldown = mgr.validate_pair_credentials(&rotated_pin, &pub_b64, &sig, &bind);
        assert!(during_cooldown.unwrap_err().contains("retry in"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_token_store_revokes_all_tokens_for_revoked_device() {
        let store = SessionTokenStore::new();
        let t1 = store.issue("phone-1");
        let t2 = store.issue("phone-1");
        let t3 = store.issue("phone-2");
        store.revoke_device("phone-1");
        assert_eq!(store.validate(&t1), None);
        assert_eq!(store.validate(&t2), None);
        assert_eq!(store.validate(&t3).as_deref(), Some("phone-2"));
    }
}
