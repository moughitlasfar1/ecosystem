use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    ChaCha20Poly1305, Nonce,
};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// Default device certificate validity (1 year).
const CERT_TTL_MS: u64 = 365 * 24 * 60 * 60 * 1000;
const BACKUP_FORMAT: &str = "ecosystem-trust-circle-backup-v1";
const BACKUP_KDF: &str = "pbkdf2-hmac-sha256";
const BACKUP_PBKDF2_ITERS: u32 = 200_000;
const BACKUP_AAD: &[u8] = b"ecosystem-circle-backup-v1";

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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrustCircleBackupBundle {
    pub format: String,
    pub kdf: String,
    pub iterations: u32,
    pub circle_id: String,
    pub circle_pubkey: String,
    pub crl_version: u64,
    pub salt_b64: String,
    pub nonce_b64: String,
    pub ciphertext_b64: String,
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut k0 = [0u8; 64];
    if key.len() > 64 {
        let digest = Sha256::digest(key);
        k0[..32].copy_from_slice(&digest);
    } else {
        k0[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0u8; 64];
    let mut opad = [0u8; 64];
    for i in 0..64 {
        ipad[i] = k0[i] ^ 0x36;
        opad[i] = k0[i] ^ 0x5c;
    }
    let mut inner_hasher = Sha256::new();
    inner_hasher.update(ipad);
    inner_hasher.update(data);
    let inner = inner_hasher.finalize();

    let mut outer_hasher = Sha256::new();
    outer_hasher.update(opad);
    outer_hasher.update(inner);
    let mut out = [0u8; 32];
    out.copy_from_slice(&outer_hasher.finalize());
    out
}

pub fn pbkdf2_hmac_sha256(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    let mut init = Vec::with_capacity(salt.len() + 4);
    init.extend_from_slice(salt);
    init.extend_from_slice(&1_u32.to_be_bytes());
    let mut u = hmac_sha256(password, &init);
    let mut t = u;
    for _ in 1..iterations.max(1) {
        u = hmac_sha256(password, &u);
        for j in 0..32 {
            t[j] ^= u[j];
        }
    }
    t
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

    pub fn circle_pubkey(&self) -> String {
        let st = self.state.lock().unwrap();
        BASE64.encode(st.root_signing_key.verifying_key().to_bytes())
    }

    pub fn is_revoked(&self, device_id: &str) -> bool {
        self.state
            .lock()
            .map(|st| st.revoked_device_ids.contains(device_id))
            .unwrap_or(false)
    }

    pub fn certificate_for(&self, device_id: &str) -> Option<DeviceCertificate> {
        let st = self.state.lock().ok()?;
        let cert = st.certificates.get(device_id)?.clone();
        let expected_pub = BASE64.encode(st.root_signing_key.verifying_key().to_bytes());
        if verify_device_certificate(&cert, &expected_pub, &st.revoked_device_ids, now_ms()) {
            Some(cert)
        } else {
            None
        }
    }

    pub fn verify_peer_certificate(
        &self,
        cert: &DeviceCertificate,
        expected_device_id: &str,
    ) -> Result<(), String> {
        if cert.device_id != expected_device_id {
            return Err("certificate device_id mismatch".to_string());
        }
        let mut st = self.state.lock().unwrap();
        let expected_pub = BASE64.encode(st.root_signing_key.verifying_key().to_bytes());
        if st.revoked_device_ids.contains(&cert.device_id) {
            return Err("device revoked in Trust Circle CRL".to_string());
        }
        if !verify_device_certificate(cert, &expected_pub, &st.revoked_device_ids, now_ms()) {
            return Err("invalid or expired Trust Circle certificate".to_string());
        }
        let should_store = st
            .certificates
            .get(&cert.device_id)
            .map(|prev| cert.serial >= prev.serial)
            .unwrap_or(true);
        if should_store {
            st.certificates.insert(cert.device_id.clone(), cert.clone());
            self.persist_locked(&st);
        }
        Ok(())
    }

    /// Verifies and applies an incoming signed `TrustCircleSyncPayload` against this circle's
    /// pinned root key with strict CRL rollback protection. Returns `(revoked_ids, changed)`.
    pub fn apply_incoming_sync(
        &self,
        payload: &TrustCircleSyncPayload,
    ) -> Result<(Vec<String>, bool), String> {
        let mut st = self.state.lock().unwrap();
        let circle_pub = BASE64.encode(st.root_signing_key.verifying_key().to_bytes());
        if payload.circle_id != st.circle_id {
            return Err("circle_id mismatch".to_string());
        }
        Self::verify_sync_payload(payload, &circle_pub, st.crl_version)?;

        let mut changed = false;
        if payload.crl_version > st.crl_version {
            st.crl_version = payload.crl_version;
            changed = true;
        }
        for rev in &payload.revoked_device_ids {
            if st.revoked_device_ids.insert(rev.clone()) {
                changed = true;
            }
            if st.certificates.remove(rev).is_some() {
                changed = true;
            }
        }
        for cert in &payload.certificates {
            if st.revoked_device_ids.contains(&cert.device_id) {
                continue;
            }
            let replace = st
                .certificates
                .get(&cert.device_id)
                .map(|prev| cert.serial > prev.serial || prev.signature != cert.signature)
                .unwrap_or(true);
            if replace {
                st.certificates.insert(cert.device_id.clone(), cert.clone());
                changed = true;
            }
        }
        if changed {
            self.persist_locked(&st);
        }
        let revoked: Vec<String> = st.revoked_device_ids.iter().cloned().collect();
        Ok((revoked, changed))
    }

    pub fn export_encrypted_backup(&self, passphrase: &str) -> Result<String, String> {
        if passphrase.chars().count() < 8 {
            return Err("Passphrase must be at least 8 characters".to_string());
        }
        let st = self.state.lock().unwrap();
        let persisted = PersistedCircle {
            circle_id: st.circle_id.clone(),
            root_seed_b64: BASE64.encode(st.root_signing_key.to_bytes()),
            next_serial: st.next_serial,
            crl_version: st.crl_version,
            certificates: st.certificates.clone(),
            revoked_device_ids: st.revoked_device_ids.clone(),
        };
        let circle_pubkey = BASE64.encode(st.root_signing_key.verifying_key().to_bytes());
        let circle_id = st.circle_id.clone();
        let crl_version = st.crl_version;
        drop(st);

        let plaintext = serde_json::to_vec(&persisted)
            .map_err(|e| format!("Failed to serialize circle state: {}", e))?;
        let mut salt = [0u8; 16];
        let mut nonce_bytes = [0u8; 12];
        OsRng.fill_bytes(&mut salt);
        OsRng.fill_bytes(&mut nonce_bytes);

        let key = pbkdf2_hmac_sha256(passphrase.as_bytes(), &salt, BACKUP_PBKDF2_ITERS);
        let cipher = ChaCha20Poly1305::new((&key).into());
        let ciphertext = cipher
            .encrypt(
                Nonce::from_slice(&nonce_bytes),
                Payload {
                    msg: &plaintext,
                    aad: BACKUP_AAD,
                },
            )
            .map_err(|_| "Encryption failed".to_string())?;

        let bundle = TrustCircleBackupBundle {
            format: BACKUP_FORMAT.to_string(),
            kdf: BACKUP_KDF.to_string(),
            iterations: BACKUP_PBKDF2_ITERS,
            circle_id,
            circle_pubkey,
            crl_version,
            salt_b64: BASE64.encode(salt),
            nonce_b64: BASE64.encode(nonce_bytes),
            ciphertext_b64: BASE64.encode(ciphertext),
        };
        serde_json::to_string_pretty(&bundle)
            .map_err(|e| format!("Failed to format backup bundle: {}", e))
    }

    pub fn import_encrypted_backup(
        &self,
        bundle_json: &str,
        passphrase: &str,
        pc_device_id: &str,
        pc_device_name: &str,
        pc_pubkey_b64: &str,
    ) -> Result<TrustCircleStatus, String> {
        let bundle: TrustCircleBackupBundle = serde_json::from_str(bundle_json)
            .map_err(|e| format!("Invalid backup JSON: {}", e))?;
        if bundle.format != BACKUP_FORMAT {
            return Err("Unsupported Trust Circle backup format".to_string());
        }
        if bundle.kdf != BACKUP_KDF {
            return Err("Unsupported backup KDF".to_string());
        }
        if !(100_000..=2_000_000).contains(&bundle.iterations) {
            return Err("Invalid backup iteration count".to_string());
        }
        let salt = BASE64
            .decode(&bundle.salt_b64)
            .map_err(|_| "Malformed backup salt".to_string())?;
        let nonce_vec = BASE64
            .decode(&bundle.nonce_b64)
            .map_err(|_| "Malformed backup nonce".to_string())?;
        let nonce_arr: [u8; 12] = nonce_vec
            .try_into()
            .map_err(|_| "Backup nonce must be 12 bytes".to_string())?;
        let ciphertext = BASE64
            .decode(&bundle.ciphertext_b64)
            .map_err(|_| "Malformed backup ciphertext".to_string())?;

        let key = pbkdf2_hmac_sha256(passphrase.as_bytes(), &salt, bundle.iterations);
        let cipher = ChaCha20Poly1305::new((&key).into());
        let plaintext = cipher
            .decrypt(
                Nonce::from_slice(&nonce_arr),
                Payload {
                    msg: &ciphertext,
                    aad: BACKUP_AAD,
                },
            )
            .map_err(|_| "Wrong passphrase or corrupted Trust Circle backup".to_string())?;

        let saved: PersistedCircle = serde_json::from_slice(&plaintext)
            .map_err(|e| format!("Malformed decrypted backup payload: {}", e))?;
        let seed_bytes = BASE64
            .decode(&saved.root_seed_b64)
            .map_err(|_| "Invalid root seed in backup".to_string())?;
        let seed_arr: [u8; 32] = seed_bytes
            .try_into()
            .map_err(|_| "Root seed must be 32 bytes".to_string())?;
        let root_signing_key = SigningKey::from_bytes(&seed_arr);
        let restored_pubkey = BASE64.encode(root_signing_key.verifying_key().to_bytes());
        if restored_pubkey != bundle.circle_pubkey || saved.circle_id != bundle.circle_id {
            return Err("Backup metadata mismatch (circle key or ID)".to_string());
        }

        {
            let mut st = self.state.lock().unwrap();
            *st = CircleState {
                circle_id: saved.circle_id,
                root_signing_key,
                next_serial: saved.next_serial,
                crl_version: saved.crl_version,
                certificates: saved.certificates,
                revoked_device_ids: saved.revoked_device_ids,
            };
            self.persist_locked(&st);
        }

        let has_valid_pc_cert = {
            let st = self.state.lock().unwrap();
            st.certificates
                .get(pc_device_id)
                .map(|c| {
                    c.device_pubkey == pc_pubkey_b64
                        && verify_device_certificate(
                            c,
                            &restored_pubkey,
                            &st.revoked_device_ids,
                            now_ms(),
                        )
                })
                .unwrap_or(false)
        };
        if !has_valid_pc_cert {
            self.issue_certificate(pc_device_id, pc_device_name, "pc", pc_pubkey_b64);
        }
        Ok(self.status())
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

    #[test]
    fn pbkdf2_hmac_sha256_matches_known_answer_vectors() {
        assert_eq!(
            hex::encode(pbkdf2_hmac_sha256(b"password", b"salt", 1)),
            "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b"
        );
        assert_eq!(
            hex::encode(pbkdf2_hmac_sha256(b"password", b"salt", 2)),
            "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43"
        );
    }

    #[test]
    fn encrypted_backup_export_restore_and_wrong_passphrase_rejection() {
        let dir1 = temp_circle_dir("backup-src");
        let dir2 = temp_circle_dir("backup-dst");
        let pc1_key = "A".repeat(44);
        let phone1_key = "B".repeat(44);
        let pc2_key = "D".repeat(44);

        let src = TrustCircleManager::new_in_dir(dir1.clone(), "pc-1", "Main PC", &pc1_key);
        let phone_cert = src.issue_certificate("phone-1", "Pixel 9", "phone", &phone1_key);
        let orig_pub = src.circle_pubkey();

        assert!(src.export_encrypted_backup("short").is_err());
        let bundle_json = src
            .export_encrypted_backup("correct horse battery staple")
            .expect("export backup");
        assert!(!bundle_json.contains("root_seed_b64"));

        let dst = TrustCircleManager::new_in_dir(dir2.clone(), "pc-2", "Spare PC", &pc2_key);
        assert_ne!(dst.circle_pubkey(), orig_pub);

        // Wrong passphrase must fail
        assert!(dst
            .import_encrypted_backup(&bundle_json, "wrong passphrase", "pc-2", "Spare PC", &pc2_key)
            .is_err());

        // Tampered ciphertext must fail AEAD tag check
        let mut tampered: TrustCircleBackupBundle = serde_json::from_str(&bundle_json).unwrap();
        let mut ct_bytes = BASE64.decode(&tampered.ciphertext_b64).unwrap();
        ct_bytes[0] ^= 0xFF;
        tampered.ciphertext_b64 = BASE64.encode(ct_bytes);
        let tampered_json = serde_json::to_string(&tampered).unwrap();
        assert!(dst
            .import_encrypted_backup(
                &tampered_json,
                "correct horse battery staple",
                "pc-2",
                "Spare PC",
                &pc2_key
            )
            .is_err());

        // Valid restore adopts original root key, keeps phone-1 cert, and issues cert for pc-2
        let restored = dst
            .import_encrypted_backup(
                &bundle_json,
                "correct horse battery staple",
                "pc-2",
                "Spare PC",
                &pc2_key,
            )
            .expect("restore backup");
        assert_eq!(restored.circle_pubkey, orig_pub);
        assert!(dst.certificate_for("pc-2").is_some());
        assert!(dst.verify_peer_certificate(&phone_cert, "phone-1").is_ok());

        let _ = fs::remove_dir_all(&dir1);
        let _ = fs::remove_dir_all(&dir2);
    }
}
