use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// Default device certificate validity (1 year).
const CERT_TTL_MS: u64 = 365 * 24 * 60 * 60 * 1000;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeviceCertificate {
    pub circle_id: String,
    pub circle_pubkey: String,
    pub device_id: String,
    pub device_name: String,
    pub device_type: String,
    pub device_pubkey: String,
    pub issued_at: u64,
    pub expires_at: u64,
    pub serial: u64,
    pub signature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrustCircleSyncPayload {
    pub circle_id: String,
    pub circle_pubkey: String,
    pub certificates: Vec<DeviceCertificate>,
    pub crl_version: u64,
    pub revoked_device_ids: Vec<String>,
    pub crl_signature: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TrustCircleStatus {
    pub circle_id: String,
    pub circle_pubkey: String,
    pub member_count: usize,
    pub revoked_count: usize,
    pub crl_version: u64,
    pub members: Vec<DeviceCertificate>,
}

#[derive(Serialize, Deserialize)]
struct PersistedCircle {
    circle_id: String,
    root_seed_b64: String,
    next_serial: u64,
    crl_version: u64,
    certificates: HashMap<String, DeviceCertificate>,
    revoked_device_ids: BTreeSet<String>,
}

struct CircleState {
    circle_id: String,
    root_signing_key: SigningKey,
    next_serial: u64,
    crl_version: u64,
    certificates: HashMap<String, DeviceCertificate>,
    revoked_device_ids: BTreeSet<String>,
}

pub struct TrustCircleManager {
    path: PathBuf,
    state: Mutex<CircleState>,
}

/// Deterministic canonical signing payload for a Trust Circle device certificate.
pub fn canonical_cert_payload(cert: &DeviceCertificate) -> Vec<u8> {
    format!(
        "ecosystem-cert-v1|{}|{}|{}|{}|{}|{}|{}",
        cert.circle_id,
        cert.device_id,
        cert.device_type,
        cert.device_pubkey,
        cert.issued_at,
        cert.expires_at,
        cert.serial
    )
    .into_bytes()
}

/// Deterministic canonical signing payload for a Trust Circle Revocation List (CRL).
pub fn canonical_crl_payload(
    circle_id: &str,
    crl_version: u64,
    revoked_device_ids: &[String],
) -> Vec<u8> {
    let mut sorted: Vec<&str> = revoked_device_ids.iter().map(|s| s.as_str()).collect();
    sorted.sort_unstable();
    sorted.dedup();
    format!(
        "ecosystem-crl-v1|{}|{}|{}",
        circle_id,
        crl_version,
        sorted.join(",")
    )
    .into_bytes()
}

pub fn verify_ed25519_b64(pubkey_b64: &str, msg: &[u8], sig_b64: &str) -> bool {
    let Ok(pub_bytes) = BASE64.decode(pubkey_b64) else {
        return false;
    };
    let Ok(pub_arr) = <[u8; 32]>::try_from(pub_bytes.as_slice()) else {
        return false;
    };
    let Ok(vk) = VerifyingKey::from_bytes(&pub_arr) else {
        return false;
    };
    let Ok(sig_bytes) = BASE64.decode(sig_b64) else {
        return false;
    };
    let Ok(sig_arr) = <[u8; 64]>::try_from(sig_bytes.as_slice()) else {
        return false;
    };
    let sig = Signature::from_bytes(&sig_arr);
    vk.verify(msg, &sig).is_ok()
}

pub fn verify_device_certificate(
    cert: &DeviceCertificate,
    expected_circle_pubkey: &str,
    revoked_ids: &BTreeSet<String>,
    now: u64,
) -> bool {
    if cert.circle_pubkey != expected_circle_pubkey {
        return false;
    }
    if revoked_ids.contains(&cert.device_id) {
        return false;
    }
    if now > cert.expires_at {
        return false;
    }
    let payload = canonical_cert_payload(cert);
    verify_ed25519_b64(expected_circle_pubkey, &payload, &cert.signature)
}

fn tighten_file_0600(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = fs::metadata(path) {
            let mut perms = meta.permissions();
            perms.set_mode(0o600);
            let _ = fs::set_permissions(path, perms);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

impl TrustCircleManager {
    pub fn new(pc_device_id: &str, pc_device_name: &str, pc_pubkey_b64: &str) -> Self {
        let base = std::env::var("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|_| std::env::var("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_else(|_| PathBuf::from("."));
        let dir = base.join("ecosystem-pc");
        Self::new_in_dir(dir, pc_device_id, pc_device_name, pc_pubkey_b64)
    }

    pub fn new_in_dir(
        dir: PathBuf,
        pc_device_id: &str,
        pc_device_name: &str,
        pc_pubkey_b64: &str,
    ) -> Self {
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("trust_circle.json");

        let state = if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(saved) = serde_json::from_str::<PersistedCircle>(&raw) {
                if let Ok(seed) = BASE64.decode(&saved.root_seed_b64) {
                    if let Ok(arr) = <[u8; 32]>::try_from(seed.as_slice()) {
                        Some(CircleState {
                            circle_id: saved.circle_id,
                            root_signing_key: SigningKey::from_bytes(&arr),
                            next_serial: saved.next_serial,
                            crl_version: saved.crl_version,
                            certificates: saved.certificates,
                            revoked_device_ids: saved.revoked_device_ids,
                        })
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        let initial = state.unwrap_or_else(|| {
            let root_key = SigningKey::generate(&mut OsRng);
            let root_pub = root_key.verifying_key().to_bytes();
            let digest = Sha256::digest(root_pub);
            let circle_id = format!("circle-{}", hex::encode(&digest[..8]));
            CircleState {
                circle_id,
                root_signing_key: root_key,
                next_serial: 1,
                crl_version: 1,
                certificates: HashMap::new(),
                revoked_device_ids: BTreeSet::new(),
            }
        });

        let mgr = Self {
            path,
            state: Mutex::new(initial),
        };
        // Ensure founding PC Hub holds a valid signed certificate in the circle.
        let has_pc = mgr
            .state
            .lock()
            .map(|g| g.certificates.contains_key(pc_device_id))
            .unwrap_or(false);
        if !has_pc {
            mgr.issue_certificate(pc_device_id, pc_device_name, "pc", pc_pubkey_b64);
        }
        mgr
    }

    fn persist_locked(&self, st: &CircleState) {
        let persisted = PersistedCircle {
            circle_id: st.circle_id.clone(),
            root_seed_b64: BASE64.encode(st.root_signing_key.to_bytes()),
            next_serial: st.next_serial,
            crl_version: st.crl_version,
            certificates: st.certificates.clone(),
            revoked_device_ids: st.revoked_device_ids.clone(),
        };
        if let Ok(json) = serde_json::to_string_pretty(&persisted) {
            if fs::write(&self.path, json).is_ok() {
                tighten_file_0600(&self.path);
            }
        }
    }

    pub fn issue_certificate(
        &self,
        device_id: &str,
        device_name: &str,
        device_type: &str,
        device_pubkey: &str,
    ) -> DeviceCertificate {
        let mut st = self.state.lock().unwrap();
        st.revoked_device_ids.remove(device_id);
        let serial = st.next_serial;
        st.next_serial += 1;
        let issued_at = now_ms();
        let expires_at = issued_at.saturating_add(CERT_TTL_MS);
        let circle_pubkey = BASE64.encode(st.root_signing_key.verifying_key().to_bytes());
        let mut cert = DeviceCertificate {
            circle_id: st.circle_id.clone(),
            circle_pubkey,
            device_id: device_id.to_string(),
            device_name: device_name.to_string(),
            device_type: device_type.to_string(),
            device_pubkey: device_pubkey.to_string(),
            issued_at,
            expires_at,
            serial,
            signature: String::new(),
        };
        let payload = canonical_cert_payload(&cert);
        let sig = st.root_signing_key.sign(&payload);
        cert.signature = BASE64.encode(sig.to_bytes());
        st.certificates.insert(device_id.to_string(), cert.clone());
        self.persist_locked(&st);
        cert
    }

    pub fn revoke_member(&self, device_id: &str) -> TrustCircleSyncPayload {
        let mut st = self.state.lock().unwrap();
        st.certificates.remove(device_id);
        st.revoked_device_ids.insert(device_id.to_string());
        st.crl_version += 1;
        self.persist_locked(&st);
        Self::build_sync_payload_locked(&st)
    }

    pub fn build_sync_payload(&self) -> TrustCircleSyncPayload {
        let st = self.state.lock().unwrap();
        Self::build_sync_payload_locked(&st)
    }

    fn build_sync_payload_locked(st: &CircleState) -> TrustCircleSyncPayload {
        let circle_pubkey = BASE64.encode(st.root_signing_key.verifying_key().to_bytes());
        let revoked: Vec<String> = st.revoked_device_ids.iter().cloned().collect();
        let crl_payload = canonical_crl_payload(&st.circle_id, st.crl_version, &revoked);
        let crl_sig = BASE64.encode(st.root_signing_key.sign(&crl_payload).to_bytes());
        let mut certs: Vec<DeviceCertificate> = st.certificates.values().cloned().collect();
        certs.sort_by(|a, b| a.serial.cmp(&b.serial));
        TrustCircleSyncPayload {
            circle_id: st.circle_id.clone(),
            circle_pubkey,
            certificates: certs,
            crl_version: st.crl_version,
            revoked_device_ids: revoked,
            crl_signature: crl_sig,
        }
    }

    /// Validates an incoming `TrustCircleSyncPayload` against a pinned `circle_pubkey`
    /// and enforces strictly non-decreasing `crl_version` (anti-rollback).
    pub fn verify_sync_payload(
        payload: &TrustCircleSyncPayload,
        expected_circle_pubkey: &str,
        min_crl_version: u64,
    ) -> Result<(), String> {
        if payload.circle_pubkey != expected_circle_pubkey {
            return Err("circle_pubkey mismatch".to_string());
        }
        if payload.crl_version < min_crl_version {
            return Err("crl_version rollback rejected".to_string());
        }
        let crl_bytes = canonical_crl_payload(
            &payload.circle_id,
            payload.crl_version,
            &payload.revoked_device_ids,
        );
        if !verify_ed25519_b64(expected_circle_pubkey, &crl_bytes, &payload.crl_signature) {
            return Err("invalid CRL signature".to_string());
        }
        let revoked_set: BTreeSet<String> = payload.revoked_device_ids.iter().cloned().collect();
        let now = now_ms();
        for cert in &payload.certificates {
            if !verify_device_certificate(cert, expected_circle_pubkey, &revoked_set, now) {
                return Err(format!("invalid certificate for {}", cert.device_id));
            }
        }
        Ok(())
    }

    pub fn status(&self) -> TrustCircleStatus {
        let st = self.state.lock().unwrap();
        let mut members: Vec<DeviceCertificate> = st.certificates.values().cloned().collect();
        members.sort_by(|a, b| a.serial.cmp(&b.serial));
        TrustCircleStatus {
            circle_id: st.circle_id.clone(),
            circle_pubkey: BASE64.encode(st.root_signing_key.verifying_key().to_bytes()),
            member_count: members.len(),
            revoked_count: st.revoked_device_ids.len(),
            crl_version: st.crl_version,
            members,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_circle_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ecosystem-circle-{}-{}",
            tag,
            uuid::Uuid::new_v4()
        ));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn issues_verifies_revokes_and_blocks_crl_rollback() {
        let dir = temp_circle_dir("lifecycle");
        let mgr = TrustCircleManager::new_in_dir(dir.clone(), "pc-1", "CachyOS", &"A".repeat(44));
        let phone_cert = mgr.issue_certificate("phone-1", "Pixel 9", "phone", &"B".repeat(44));
        let tv_cert = mgr.issue_certificate("tv-1", "Android TV", "tv", &"C".repeat(44));

        let sync1 = mgr.build_sync_payload();
        assert_eq!(sync1.certificates.len(), 3);
        assert!(TrustCircleManager::verify_sync_payload(&sync1, &sync1.circle_pubkey, 1).is_ok());

        // Tampered certificate MUST fail verification
        let mut bad_cert = phone_cert.clone();
        bad_cert.device_pubkey = "Z".repeat(44);
        assert!(!verify_device_certificate(
            &bad_cert,
            &sync1.circle_pubkey,
            &BTreeSet::new(),
            now_ms()
        ));

        // Revoking phone-1 increments CRL version and invalidates phone-1's cert offline
        let sync2 = mgr.revoke_member("phone-1");
        assert_eq!(sync2.crl_version, sync1.crl_version + 1);
        assert!(sync2.revoked_device_ids.contains(&"phone-1".to_string()));
        assert!(TrustCircleManager::verify_sync_payload(&sync2, &sync2.circle_pubkey, sync2.crl_version).is_ok());

        let revoked_set: BTreeSet<String> = sync2.revoked_device_ids.iter().cloned().collect();
        assert!(!verify_device_certificate(&phone_cert, &sync2.circle_pubkey, &revoked_set, now_ms()));
        assert!(verify_device_certificate(&tv_cert, &sync2.circle_pubkey, &revoked_set, now_ms()));

        // Replaying old CRL (sync1) after sync2 MUST fail anti-rollback check
        assert!(TrustCircleManager::verify_sync_payload(&sync1, &sync2.circle_pubkey, sync2.crl_version).is_err());

        let _ = fs::remove_dir_all(&dir);
    }
}
