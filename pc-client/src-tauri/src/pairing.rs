use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use ed25519_dalek::{Signature, SigningKey, Verifier, VerifyingKey};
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
use uuid::Uuid;

pub const MAX_PIN_ATTEMPTS: u32 = 5;
pub const PIN_COOLDOWN_SECS: u64 = 30;
pub const SESSION_TOKEN_TTL_SECS: u64 = 24 * 60 * 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairedPeer {
    pub device_id: String,
    pub device_name: String,
    pub device_type: String,
    pub public_key: String,
    pub paired_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedIdentity {
    device_id: String,
    signing_key_b64: String,
}

struct PinState {
    active_pin: String,
    failed_attempts: u32,
    cooldown_until: Option<Instant>,
}

struct SessionEntry {
    device_id: String,
    issued_at: Instant,
}

/// Thread-safe per-session Bearer token store gating HTTP `:8901` file endpoints.
/// Tokens are issued only after Ed25519 authentication or verified PIN pairing,
/// and revoked immediately when the peer's WebSocket closes.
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
        // Constant-time scan over active tokens to prevent timing side-channels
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
}

pub struct PairingManager {
    device_id: String,
    signing_key: SigningKey,
    pin_state: Mutex<PinState>,
    trusted_peers: Mutex<HashMap<String, PairedPeer>>,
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

/// Constant-time string comparison (returns false on length mismatch without leaking content).
pub fn constant_time_str_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    bool::from(ab.ct_eq(bb))
}

/// Verifies a Base64-encoded Ed25519 signature over `nonce` against a Base64-encoded 32-byte public key.
pub fn verify_ed25519_signature(
    public_key_b64: &str,
    nonce: &[u8],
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
        .verify(nonce, &signature)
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
        let loaded = Self::load_peers(&store_path);

        println!(
            "[Ecosystem][Identity] Stable PC ID: {} (fp: {}, trusted peers: {})",
            device_id,
            sha256_fingerprint_bytes(signing_key.verifying_key().as_bytes()),
            loaded.len()
        );

        Self {
            device_id,
            signing_key,
            pin_state: Mutex::new(PinState {
                active_pin: pin,
                failed_attempts: 0,
                cooldown_until: None,
            }),
            trusted_peers: Mutex::new(loaded),
            store_path,
        }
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

    pub fn public_key_b64(&self) -> String {
        BASE64.encode(self.signing_key.verifying_key().to_bytes())
    }

    pub fn fingerprint(&self) -> String {
        sha256_fingerprint_bytes(self.signing_key.verifying_key().as_bytes())
    }

    pub fn current_pin(&self) -> String {
        self.pin_state
            .lock()
            .map(|s| s.active_pin.clone())
            .unwrap_or_else(|_| "000000".to_string())
    }

    pub fn rotate_pin(&self) -> String {
        let next = Self::generate_random_pin();
        if let Ok(mut state) = self.pin_state.lock() {
            state.active_pin = next.clone();
            state.failed_attempts = 0;
            state.cooldown_until = None;
        }
        next
    }

    /// Authenticates an already-paired peer by verifying an Ed25519 signature over `nonce`
    /// using the peer's stored public key.
    pub fn verify_trusted_peer_signature(
        &self,
        device_id: &str,
        nonce: &[u8],
        signature_b64: &str,
    ) -> Result<PairedPeer, String> {
        let peer = self
            .trusted_peers
            .lock()
            .ok()
            .and_then(|peers| peers.get(device_id).cloned())
            .ok_or_else(|| "Peer is not paired".to_string())?;

        verify_ed25519_signature(&peer.public_key, nonce, signature_b64)?;
        Ok(peer)
    }

    /// Pairs a device after:
    /// 1. Checking brute-force cooldown.
    /// 2. Verifying Ed25519 proof-of-possession (`signature` over `nonce` with `public_key`).
    /// 3. Validating the 6-digit PIN in constant time (rotating PIN + 30s cooldown after 5 failures).
    pub fn verify_and_pair(
        &self,
        pin: &str,
        device_id: String,
        device_name: String,
        device_type: String,
        public_key: String,
        signature: &str,
        nonce: &[u8],
        timestamp: u64,
    ) -> Result<PairedPeer, String> {
        // Proof-of-possession check: caller must actually hold the private key for `public_key`
        verify_ed25519_signature(&public_key, nonce, signature)
            .map_err(|e| format!("Proof-of-possession failed: {}", e))?;

        let mut pin_state = self
            .pin_state
            .lock()
            .map_err(|_| "Pairing state lock poisoned".to_string())?;

        let now = Instant::now();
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

        // Valid PIN: rotate immediately and reset attempt counter
        pin_state.active_pin = Self::generate_random_pin();
        pin_state.failed_attempts = 0;
        pin_state.cooldown_until = None;
        drop(pin_state);

        let peer = PairedPeer {
            device_id: device_id.clone(),
            device_name,
            device_type,
            public_key,
            paired_at: timestamp,
        };

        if let Ok(mut peers) = self.trusted_peers.lock() {
            peers.insert(device_id, peer.clone());
            self.save_peers(&peers);
        }

        Ok(peer)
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
    fn identity_file_has_strict_0600_permissions_and_sha256_fingerprint() {
        let dir = temp_dir("perms");
        let mgr = PairingManager::new_in_dir(dir.clone());
        let fp = mgr.fingerprint();
        assert_eq!(fp.len(), 16);
        assert!(fp.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(Some(fp), sha256_fingerprint_b64(&mgr.public_key_b64()));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let meta = fs::metadata(dir.join("identity.json")).expect("identity.json created");
            assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pair_requires_valid_ed25519_proof_of_possession() {
        let dir = temp_dir("pop");
        let mgr = PairingManager::new_in_dir(dir.clone());
        let pin = mgr.current_pin();
        let nonce = generate_challenge_nonce();

        let client_key = SigningKey::generate(&mut OsRng);
        let pub_b64 = BASE64.encode(client_key.verifying_key().to_bytes());
        let wrong_sig = BASE64.encode(client_key.sign(b"different-nonce").to_bytes());

        // Signature over wrong nonce must fail even with right PIN
        let err = mgr.verify_and_pair(
            &pin,
            "phone-1".into(),
            "Pixel".into(),
            "phone".into(),
            pub_b64.clone(),
            &wrong_sig,
            &nonce,
            1,
        );
        assert!(err.is_err());
        assert!(!mgr.is_trusted("phone-1"));

        // Valid signature over exact nonce must succeed
        let good_sig = BASE64.encode(client_key.sign(&nonce).to_bytes());
        let ok = mgr.verify_and_pair(
            &pin,
            "phone-1".into(),
            "Pixel".into(),
            "phone".into(),
            pub_b64,
            &good_sig,
            &nonce,
            2,
        );
        assert!(ok.is_ok());
        assert!(mgr.is_trusted("phone-1"));

        // Subsequent challenge-response authentication with a fresh nonce works
        let nonce2 = generate_challenge_nonce();
        let sig2 = BASE64.encode(client_key.sign(&nonce2).to_bytes());
        assert!(mgr
            .verify_trusted_peer_signature("phone-1", &nonce2, &sig2)
            .is_ok());

        // Forged key cannot authenticate as phone-1
        let attacker_key = SigningKey::generate(&mut OsRng);
        let forged_sig = BASE64.encode(attacker_key.sign(&nonce2).to_bytes());
        assert!(mgr
            .verify_trusted_peer_signature("phone-1", &nonce2, &forged_sig)
            .is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pin_rotates_and_locks_out_after_five_failures() {
        let dir = temp_dir("lockout");
        let mgr = PairingManager::new_in_dir(dir.clone());
        let initial_pin = mgr.current_pin();
        let bad_pin = if initial_pin == "000000" {
            "111111"
        } else {
            "000000"
        };

        let client_key = SigningKey::generate(&mut OsRng);
        let pub_b64 = BASE64.encode(client_key.verifying_key().to_bytes());
        let nonce = generate_challenge_nonce();
        let sig = BASE64.encode(client_key.sign(&nonce).to_bytes());

        for i in 1..=MAX_PIN_ATTEMPTS {
            let res = mgr.verify_and_pair(
                bad_pin,
                "phone-brute".into(),
                "Attacker".into(),
                "phone".into(),
                pub_b64.clone(),
                &sig,
                &nonce,
                i as u64,
            );
            assert!(res.is_err());
            if i == MAX_PIN_ATTEMPTS {
                assert!(res.unwrap_err().contains("Too many failed PIN attempts"));
            }
        }

        // Even with the NEW rotated PIN, cooldown rejects immediately
        let rotated_pin = mgr.current_pin();
        let during_cooldown = mgr.verify_and_pair(
            &rotated_pin,
            "phone-brute".into(),
            "Attacker".into(),
            "phone".into(),
            pub_b64,
            &sig,
            &nonce,
            99,
        );
        assert!(during_cooldown.is_err());
        assert!(during_cooldown.unwrap_err().contains("retry in"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_token_store_issues_validates_and_revokes() {
        let store = SessionTokenStore::new();
        let token = store.issue("phone-1");
        assert_eq!(token.len(), 64);
        assert_eq!(store.validate(&token).as_deref(), Some("phone-1"));
        assert_eq!(store.validate("invalid-token"), None);
        store.revoke(&token);
        assert_eq!(store.validate(&token), None);
    }
}
