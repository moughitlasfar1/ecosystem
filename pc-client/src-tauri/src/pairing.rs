use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use ed25519_dalek::SigningKey;
use rand::rngs::OsRng;
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use uuid::Uuid;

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

pub struct PairingManager {
    device_id: String,
    signing_key: SigningKey,
    active_pin: Mutex<String>,
    trusted_peers: Mutex<HashMap<String, PairedPeer>>,
    store_path: PathBuf,
}

impl PairingManager {
    pub fn new() -> Self {
        let config_dir = Self::config_dir();
        let identity_path = config_dir.join("identity.json");
        let store_path = config_dir.join("paired_peers.json");

        let (device_id, signing_key) = Self::load_or_create_identity(&identity_path);
        let pin = Self::generate_random_pin();
        let loaded = Self::load_peers(&store_path);

        println!(
            "[Ecosystem][Identity] Stable PC ID: {} (trusted peers: {})",
            device_id,
            loaded.len()
        );

        Self {
            device_id,
            signing_key,
            active_pin: Mutex::new(pin),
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

        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&saved) {
            let _ = fs::write(path, json);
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
        if let Some(parent) = self.store_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(peers) {
            let _ = fs::write(&self.store_path, json);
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
        let b64 = self.public_key_b64();
        b64.chars().take(12).collect()
    }

    pub fn current_pin(&self) -> String {
        self.active_pin
            .lock()
            .map(|p| p.clone())
            .unwrap_or_else(|_| "000000".to_string())
    }

    pub fn rotate_pin(&self) -> String {
        let next = Self::generate_random_pin();
        if let Ok(mut pin) = self.active_pin.lock() {
            *pin = next.clone();
        }
        next
    }

    /// Recognizes already-paired devices automatically by matching `device_id` + `public_key`
    /// (bypassing PIN), or validates the 6-digit one-time PIN for brand-new devices.
    pub fn verify_and_pair(
        &self,
        pin: &str,
        device_id: String,
        device_name: String,
        device_type: String,
        public_key: String,
        timestamp: u64,
    ) -> Result<PairedPeer, String> {
        if let Ok(peers) = self.trusted_peers.lock() {
            if let Some(existing) = peers.get(&device_id) {
                if existing.public_key == public_key {
                    return Ok(existing.clone());
                }
            }
        }

        let expected = self.current_pin();
        if pin != expected {
            return Err("Invalid 6-digit pairing PIN".to_string());
        }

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

        let _ = self.rotate_pin();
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
