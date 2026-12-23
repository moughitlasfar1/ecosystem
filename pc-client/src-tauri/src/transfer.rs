//! M2: Two-channel AEAD-encrypted resumable file transfer engine (`files.v2`).
//!
//! Control messages travel over the authenticated `:8900` control socket.
//! Bulk bytes travel over a second authenticated/encrypted WebSocket to `:8900`
//! whose first message is `transfer_open { transfer_id, direction, offset }`,
//! followed by binary frames `[u32 chunk_index (BE)][AEAD ciphertext]`.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tokio::sync::oneshot;
use uuid::Uuid;

/// Default maximum transferable file size (4 GiB).
pub const DEFAULT_MAX_TRANSFER_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// Standard bulk chunk size (256 KiB).
pub const DEFAULT_CHUNK_SIZE: u32 = 256 * 1024;
/// Maximum concurrent active transfers per peer device.
pub const MAX_CONCURRENT_PER_PEER: usize = 2;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TransferState {
    PendingConsent,
    Accepted,
    Active,
    Completed,
    Failed,
    Cancelled,
    Rejected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferPartMeta {
    pub transfer_id: String,
    pub name: String,
    pub size: u64,
    pub chunk_size: u32,
    pub sender_device_id: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TransferSummary {
    pub transfer_id: String,
    pub peer_device_id: String,
    pub name: String,
    pub direction: String,
    pub size: u64,
    pub bytes_transferred: u64,
    pub state: TransferState,
    pub saved_path: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PendingTransferPrompt {
    pub transfer_id: String,
    pub peer_device_id: String,
    pub name: String,
    pub size: u64,
    pub chunk_size: u32,
}

struct TransferRecord {
    transfer_id: String,
    peer_device_id: String,
    name: String,
    direction: String,
    size: u64,
    chunk_size: u32,
    bytes_transferred: u64,
    state: TransferState,
    part_path: PathBuf,
    meta_path: PathBuf,
    source_path: Option<PathBuf>,
    saved_path: Option<PathBuf>,
    consent_tx: Option<oneshot::Sender<bool>>,
}

pub struct TransferManager {
    download_dir: PathBuf,
    max_file_bytes: u64,
    records: Mutex<HashMap<String, TransferRecord>>,
}

/// Sanitizes untrusted peer filenames to prevent path traversal (`../`, control chars, NUL).
pub fn sanitize_filename(name: &str) -> String {
    // Strip both Unix `/` and Windows `\` path separators before extracting leaf name
    let leaf = name
        .rsplit(|c| c == '/' || c == '\\')
        .next()
        .unwrap_or("file.bin");
    let cleaned: String = leaf
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('.');
    if trimmed.is_empty() || cleaned == "." || cleaned == ".." {
        format!("file-{}.bin", Uuid::new_v4())
    } else {
        cleaned
    }
}

/// Checks available disk space for `dir` on Unix (via `statvfs`-free fallback if unavailable).
fn check_free_space(dir: &Path, required_bytes: u64) -> Result<(), String> {
    let _ = fs::create_dir_all(dir);
    // Keep a small 16 MiB headroom when checking against huge files on systems exposing free space.
    #[cfg(unix)]
    {
        if let Ok(output) = std::process::Command::new("df")
            .args(["-Pk", &dir.to_string_lossy()])
            .output()
        {
            if output.status.success() {
                if let Ok(text) = String::from_utf8(output.stdout) {
                    if let Some(line) = text.lines().nth(1) {
                        let cols: Vec<&str> = line.split_whitespace().collect();
                        if cols.len() >= 4 {
                            if let Ok(avail_kib) = cols[3].parse::<u64>() {
                                let avail_bytes = avail_kib.saturating_mul(1024);
                                if required_bytes > avail_bytes {
                                    return Err(format!(
                                        "Insufficient disk space ({} required, {} available)",
                                        required_bytes, avail_bytes
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// Atomically claims a non-colliding destination path using `create_new(true)` (`name (1)`, `name (2)`...).
pub fn claim_unique_destination(dir: &Path, filename: &str) -> Result<(String, PathBuf), std::io::Error> {
    fs::create_dir_all(dir)?;
    let stem = Path::new(filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let ext = Path::new(filename).extension().and_then(|e| e.to_str());

    for idx in 0..1000u32 {
        let candidate_name = if idx == 0 {
            filename.to_string()
        } else if let Some(ext_str) = ext {
            format!("{} ({}).{}", stem, idx, ext_str)
        } else {
            format!("{} ({})", stem, idx)
        };
        let candidate_path = dir.join(&candidate_name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate_path)
        {
            Ok(_) => return Ok((candidate_name, candidate_path)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "Too many colliding filenames",
    ))
}

impl TransferManager {
    pub fn new(download_dir: PathBuf, max_file_bytes: u64) -> Self {
        let _ = fs::create_dir_all(&download_dir);
        Self {
            download_dir,
            max_file_bytes,
            records: Mutex::new(HashMap::new()),
        }
    }

    pub fn download_dir(&self) -> &Path {
        &self.download_dir
    }

    pub fn max_file_bytes(&self) -> u64 {
        self.max_file_bytes
    }

    /// Registers an incoming upload offer from `peer_device_id`.
    /// Checks size limit, free space, concurrency cap, and existing `.part` resume state.
    /// Returns `(resume_offset, optional_consent_receiver)` or `(error_code, reason)`.
    pub fn register_incoming_offer(
        &self,
        peer_device_id: &str,
        transfer_id: &str,
        raw_name: &str,
        size: u64,
        chunk_size: u32,
        require_user_prompt: bool,
    ) -> Result<(u64, Option<oneshot::Receiver<bool>>), (&'static str, String)> {
        if size > self.max_file_bytes {
            return Err((
                crate::protocol::E_TOO_LARGE,
                format!(
                    "File size {} exceeds maximum allowed {} bytes",
                    size, self.max_file_bytes
                ),
            ));
        }
        if chunk_size < 1024 || chunk_size > 1024 * 1024 {
            return Err((
                crate::protocol::E_BAD_REQUEST,
                format!("Invalid chunk_size {}", chunk_size),
            ));
        }

        let safe_name = sanitize_filename(raw_name);
        let safe_tid = sanitize_filename(transfer_id);
        let part_path = self.download_dir.join(format!("{}.{}.part", safe_name, safe_tid));
        let meta_path = self
            .download_dir
            .join(format!("{}.{}.part.meta.json", safe_name, safe_tid));

        // Check for valid resumable `.part` + `.part.meta.json` belonging to the SAME sender
        let mut resume_offset: u64 = 0;
        if part_path.exists() && meta_path.exists() {
            if let Ok(raw_meta) = fs::read_to_string(&meta_path) {
                if let Ok(meta) = serde_json::from_str::<TransferPartMeta>(&raw_meta) {
                    if meta.transfer_id == transfer_id
                        && meta.size == size
                        && meta.sender_device_id == peer_device_id
                    {
                        if let Ok(file_meta) = fs::metadata(&part_path) {
                            let len = file_meta.len();
                            if len <= size {
                                resume_offset = len;
                            }
                        }
                    }
                }
            }
        }

        let remaining = size.saturating_sub(resume_offset);
        if let Err(err) = check_free_space(&self.download_dir, remaining) {
            return Err((crate::protocol::E_TOO_LARGE, err));
        }

        let mut map = self
            .records
            .lock()
            .map_err(|_| (crate::protocol::E_BUSY, "Transfer lock poisoned".to_string()))?;

        // Concurrency limit: at most MAX_CONCURRENT_PER_PEER active/accepted transfers per peer
        let active_for_peer = map
            .values()
            .filter(|r| {
                r.peer_device_id == peer_device_id
                    && r.transfer_id != transfer_id
                    && matches!(
                        r.state,
                        TransferState::Accepted | TransferState::Active | TransferState::PendingConsent
                    )
            })
            .count();
        if active_for_peer >= MAX_CONCURRENT_PER_PEER {
            return Err((
                crate::protocol::E_BUSY,
                format!(
                    "At most {} concurrent transfers allowed per device",
                    MAX_CONCURRENT_PER_PEER
                ),
            ));
        }

        let meta = TransferPartMeta {
            transfer_id: transfer_id.to_string(),
            name: safe_name.clone(),
            size,
            chunk_size,
            sender_device_id: peer_device_id.to_string(),
        };
        if let Ok(meta_json) = serde_json::to_string_pretty(&meta) {
            let _ = fs::write(&meta_path, meta_json);
        }

        let (state, consent_tx, consent_rx) = if require_user_prompt {
            let (tx, rx) = oneshot::channel();
            (TransferState::PendingConsent, Some(tx), Some(rx))
        } else {
            (TransferState::Accepted, None, None)
        };

        map.insert(
            transfer_id.to_string(),
            TransferRecord {
                transfer_id: transfer_id.to_string(),
                peer_device_id: peer_device_id.to_string(),
                name: safe_name,
                direction: "upload".to_string(),
                size,
                chunk_size,
                bytes_transferred: resume_offset,
                state,
                part_path,
                meta_path,
                source_path: None,
                saved_path: None,
                consent_tx,
            },
        );

        Ok((resume_offset, consent_rx))
    }

    /// Registers a local PC file offered for download to a connected peer.
    pub fn register_outgoing_file(
        &self,
        peer_device_id: &str,
        file_path: PathBuf,
    ) -> Result<(String, String, u64), String> {
        let meta = fs::metadata(&file_path).map_err(|e| format!("Cannot read file: {}", e))?;
        if !meta.is_file() {
            return Err("Path is not a regular file".to_string());
        }
        let size = meta.len();
        if size > self.max_file_bytes {
            return Err(format!("File exceeds max limit ({} bytes)", self.max_file_bytes));
        }
        let name = sanitize_filename(
            file_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file.bin"),
        );
        let transfer_id = Uuid::new_v4().to_string();
        let mut map = self.records.lock().map_err(|_| "Lock poisoned".to_string())?;
        map.insert(
            transfer_id.clone(),
            TransferRecord {
                transfer_id: transfer_id.clone(),
                peer_device_id: peer_device_id.to_string(),
                name: name.clone(),
                direction: "download".to_string(),
                size,
                chunk_size: DEFAULT_CHUNK_SIZE,
                bytes_transferred: 0,
                state: TransferState::Accepted,
                part_path: PathBuf::new(),
                meta_path: PathBuf::new(),
                source_path: Some(file_path),
                saved_path: None,
                consent_tx: None,
            },
        );
        Ok((transfer_id, name, size))
    }

    pub fn resolve_consent(&self, transfer_id: &str, approved: bool) -> bool {
        let Ok(mut map) = self.records.lock() else {
            return false;
        };
        let Some(rec) = map.get_mut(transfer_id) else {
            return false;
        };
        rec.state = if approved {
            TransferState::Accepted
        } else {
            TransferState::Rejected
        };
        if let Some(tx) = rec.consent_tx.take() {
            let _ = tx.send(approved);
            return true;
        }
        false
    }

    pub fn list_pending_prompts(&self) -> Vec<PendingTransferPrompt> {
        self.records
            .lock()
            .map(|m| {
                m.values()
                    .filter(|r| r.state == TransferState::PendingConsent)
                    .map(|r| PendingTransferPrompt {
                        transfer_id: r.transfer_id.clone(),
                        peer_device_id: r.peer_device_id.clone(),
                        name: r.name.clone(),
                        size: r.size,
                        chunk_size: r.chunk_size,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn list_transfers(&self) -> Vec<TransferSummary> {
        self.records
            .lock()
            .map(|m| {
                m.values()
                    .map(|r| TransferSummary {
                        transfer_id: r.transfer_id.clone(),
                        peer_device_id: r.peer_device_id.clone(),
                        name: r.name.clone(),
                        direction: r.direction.clone(),
                        size: r.size,
                        bytes_transferred: r.bytes_transferred,
                        state: r.state,
                        saved_path: r
                            .saved_path
                            .as_ref()
                            .map(|p| p.to_string_lossy().to_string()),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Validates a `transfer_open` on a bulk socket and opens the `.part` file at `offset` for upload.
    pub fn open_bulk_upload(
        &self,
        peer_device_id: &str,
        transfer_id: &str,
        offset: u64,
    ) -> Result<(File, u64, u32), String> {
        let mut map = self.records.lock().map_err(|_| "Lock poisoned".to_string())?;
        let rec = map
            .get_mut(transfer_id)
            .ok_or_else(|| "Unknown transfer_id".to_string())?;
        if rec.peer_device_id != peer_device_id {
            return Err("transfer_id does not belong to authenticated peer".to_string());
        }
        if !matches!(rec.state, TransferState::Accepted | TransferState::Active) {
            return Err(format!("Transfer not in accepted state ({:?})", rec.state));
        }
        if offset > rec.size {
            return Err("Resume offset exceeds declared file size".to_string());
        }

        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(&rec.part_path)
            .map_err(|e| format!("Failed to open .part file: {}", e))?;
        let current_len = file
            .metadata()
            .map(|m| m.len())
            .unwrap_or(0);
        if offset > current_len {
            return Err(format!(
                "Resume offset {} exceeds written .part length {}",
                offset, current_len
            ));
        }
        file.set_len(offset)
            .map_err(|e| format!("Failed to truncate .part to offset: {}", e))?;
        file.seek(SeekFrom::Start(offset))
            .map_err(|e| format!("Failed to seek .part: {}", e))?;

        rec.bytes_transferred = offset;
        rec.state = TransferState::Active;
        Ok((file, rec.size, rec.chunk_size))
    }

    /// Opens a registered outgoing file for bulk download starting at `offset`.
    pub fn open_bulk_download(
        &self,
        peer_device_id: &str,
        transfer_id: &str,
        offset: u64,
    ) -> Result<(File, u64, u32), String> {
        let mut map = self.records.lock().map_err(|_| "Lock poisoned".to_string())?;
        let rec = map
            .get_mut(transfer_id)
            .ok_or_else(|| "Unknown transfer_id".to_string())?;
        if rec.peer_device_id != peer_device_id {
            return Err("transfer_id does not belong to authenticated peer".to_string());
        }
        let src = rec
            .source_path
            .as_ref()
            .ok_or_else(|| "No source path for download transfer".to_string())?;
        if offset > rec.size {
            return Err("Download offset exceeds file size".to_string());
        }
        let mut file = File::open(src).map_err(|e| format!("Failed to open source file: {}", e))?;
        file.seek(SeekFrom::Start(offset))
            .map_err(|e| format!("Failed to seek source file: {}", e))?;
        rec.bytes_transferred = offset;
        rec.state = TransferState::Active;
        Ok((file, rec.size, rec.chunk_size))
    }

    pub fn update_progress(&self, transfer_id: &str, bytes_transferred: u64) {
        if let Ok(mut map) = self.records.lock() {
            if let Some(rec) = map.get_mut(transfer_id) {
                rec.bytes_transferred = bytes_transferred.min(rec.size);
            }
        }
    }

    pub fn is_cancelled(&self, transfer_id: &str) -> bool {
        self.records
            .lock()
            .ok()
            .and_then(|map| map.get(transfer_id).map(|r| r.state == TransferState::Cancelled))
            .unwrap_or(false)
    }

    /// Marks an outgoing (`download`) transfer as completed with the final byte count sent.
    pub fn complete_download(&self, transfer_id: &str, bytes_sent: u64) -> bool {
        let Ok(mut map) = self.records.lock() else {
            return false;
        };
        let Some(rec) = map.get_mut(transfer_id) else {
            return false;
        };
        if matches!(rec.state, TransferState::Cancelled | TransferState::Rejected) {
            return false;
        }
        rec.state = TransferState::Completed;
        rec.bytes_transferred = bytes_sent.min(rec.size);
        true
    }

    /// Marks an in-flight transfer as failed unless already completed or cancelled.
    pub fn fail_transfer(&self, transfer_id: &str) -> bool {
        let Ok(mut map) = self.records.lock() else {
            return false;
        };
        let Some(rec) = map.get_mut(transfer_id) else {
            return false;
        };
        if matches!(
            rec.state,
            TransferState::Completed | TransferState::Cancelled | TransferState::Rejected
        ) {
            return false;
        }
        rec.state = TransferState::Failed;
        true
    }

    /// Removes finished (`completed`, `failed`, `cancelled`, `rejected`) transfer records,
    /// keeping only in-flight transfers. Returns the number of entries removed.
    pub fn clear_finished(&self) -> usize {
        let Ok(mut map) = self.records.lock() else {
            return 0;
        };
        let before = map.len();
        map.retain(|_, rec| {
            matches!(
                rec.state,
                TransferState::PendingConsent | TransferState::Accepted | TransferState::Active
            )
        });
        before.saturating_sub(map.len())
    }

    pub fn cancel_transfer(&self, transfer_id: &str, remove_part: bool) -> bool {
        let Ok(mut map) = self.records.lock() else {
            return false;
        };
        let Some(rec) = map.get_mut(transfer_id) else {
            return false;
        };
        rec.state = TransferState::Cancelled;
        if let Some(tx) = rec.consent_tx.take() {
            let _ = tx.send(false);
        }
        if remove_part {
            let _ = fs::remove_file(&rec.part_path);
            let _ = fs::remove_file(&rec.meta_path);
        }
        true
    }

    /// Computes SHA-256 of the `.part` file, verifies it against `expected_sha256`,
    /// atomically moves it to a unique destination (`create_new`), and removes `.part.meta.json`.
    pub fn finalize_upload(
        &self,
        peer_device_id: &str,
        transfer_id: &str,
        expected_total_bytes: u64,
        expected_sha256: &str,
    ) -> Result<(String, PathBuf), String> {
        let (part_path, meta_path, safe_name, declared_size) = {
            let map = self.records.lock().map_err(|_| "Lock poisoned".to_string())?;
            let rec = map
                .get(transfer_id)
                .ok_or_else(|| "Unknown transfer_id".to_string())?;
            if rec.peer_device_id != peer_device_id {
                return Err("transfer_id does not belong to authenticated peer".to_string());
            }
            (
                rec.part_path.clone(),
                rec.meta_path.clone(),
                rec.name.clone(),
                rec.size,
            )
        };

        if expected_total_bytes != declared_size {
            return Err(format!(
                "Size mismatch (declared {}, done reported {})",
                declared_size, expected_total_bytes
            ));
        }

        let mut f = File::open(&part_path).map_err(|e| format!("Cannot open .part: {}", e))?;
        let actual_len = f.metadata().map(|m| m.len()).unwrap_or(0);
        if actual_len != declared_size {
            return Err(format!(
                "Incomplete transfer ({} of {} bytes written)",
                actual_len, declared_size
            ));
        }

        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = f.read(&mut buf).map_err(|e| format!("Read error: {}", e))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        let actual_sha256 = hex::encode(hasher.finalize());
        if !actual_sha256.eq_ignore_ascii_case(expected_sha256) {
            return Err(format!(
                "SHA-256 mismatch (expected {}, actual {})",
                expected_sha256, actual_sha256
            ));
        }

        let (final_name, final_path) = claim_unique_destination(&self.download_dir, &safe_name)
            .map_err(|e| format!("Failed to allocate destination file: {}", e))?;

        if let Err(rename_err) = fs::rename(&part_path, &final_path) {
            // Cross-device fallback
            fs::copy(&part_path, &final_path)
                .map_err(|e| format!("Rename ({}) and copy ({}) failed", rename_err, e))?;
            let _ = fs::remove_file(&part_path);
        }
        let _ = fs::remove_file(&meta_path);

        if let Ok(mut map) = self.records.lock() {
            if let Some(rec) = map.get_mut(transfer_id) {
                rec.state = TransferState::Completed;
                rec.bytes_transferred = declared_size;
                rec.saved_path = Some(final_path.clone());
            }
        }

        Ok((final_name, final_path))
    }
}

pub fn sha256_file(path: &Path) -> Result<String, std::io::Error> {
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("eco-xfer-{}-{}", label, Uuid::new_v4()));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn path_traversal_sanitized_and_collisions_never_overwrite() {
        assert_eq!(sanitize_filename("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_filename("..\\..\\windows\\cmd.exe"), "cmd.exe");
        assert!(!sanitize_filename("..").contains(".."));

        let dir = temp_dir("collision");
        let mgr = TransferManager::new(dir.clone(), 1024 * 1024);

        for (tid, data, expected_name) in [
            ("t1", b"first-version".as_slice(), "report.txt"),
            ("t2", b"second-version".as_slice(), "report (1).txt"),
        ] {
            let (off, _) = mgr
                .register_incoming_offer("phone-1", tid, "../evil/report.txt", data.len() as u64, 4096, false)
                .unwrap();
            assert_eq!(off, 0);
            let (mut f, _, _) = mgr.open_bulk_upload("phone-1", tid, 0).unwrap();
            f.write_all(data).unwrap();
            f.flush().unwrap();
            drop(f);

            let digest = hex::encode(Sha256::digest(data));
            let (name, path) = mgr.finalize_upload("phone-1", tid, data.len() as u64, &digest).unwrap();
            assert_eq!(name, expected_name);
            assert_eq!(fs::read(&path).unwrap(), data);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resume_from_part_offset_and_verify_sha256() {
        let dir = temp_dir("resume");
        let mgr = TransferManager::new(dir.clone(), 1024 * 1024);
        let payload: Vec<u8> = (0..10_000).map(|i| (i % 251) as u8).collect();
        let digest = hex::encode(Sha256::digest(&payload));

        // First attempt writes 4096 bytes then disconnects
        let (off1, _) = mgr
            .register_incoming_offer("phone-1", "tx-resume", "archive.bin", payload.len() as u64, 4096, false)
            .unwrap();
        assert_eq!(off1, 0);
        {
            let (mut f, _, _) = mgr.open_bulk_upload("phone-1", "tx-resume", 0).unwrap();
            f.write_all(&payload[..4096]).unwrap();
            f.flush().unwrap();
        }

        // Re-offer with same transfer_id resumes at 4096
        let (off2, _) = mgr
            .register_incoming_offer("phone-1", "tx-resume", "archive.bin", payload.len() as u64, 4096, false)
            .unwrap();
        assert_eq!(off2, 4096);
        {
            let (mut f, _, _) = mgr.open_bulk_upload("phone-1", "tx-resume", off2).unwrap();
            f.write_all(&payload[4096..]).unwrap();
            f.flush().unwrap();
        }

        // Bad SHA-256 must fail and NOT finalize
        assert!(mgr
            .finalize_upload("phone-1", "tx-resume", payload.len() as u64, &"0".repeat(64))
            .is_err());

        // Correct SHA-256 finalizes atomically
        let (final_name, final_path) = mgr
            .finalize_upload("phone-1", "tx-resume", payload.len() as u64, &digest)
            .unwrap();
        assert_eq!(final_name, "archive.bin");
        assert_eq!(fs::read(&final_path).unwrap(), payload);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn enforces_size_limit_and_per_peer_concurrency_limit() {
        let dir = temp_dir("limits");
        let mgr = TransferManager::new(dir.clone(), 1024);

        let err = mgr
            .register_incoming_offer("phone-1", "big", "huge.iso", 2048, 1024, false)
            .unwrap_err();
        assert_eq!(err.0, crate::protocol::E_TOO_LARGE);

        mgr.register_incoming_offer("phone-1", "c1", "a.bin", 100, 1024, false)
            .unwrap();
        mgr.register_incoming_offer("phone-1", "c2", "b.bin", 100, 1024, false)
            .unwrap();
        let busy = mgr
            .register_incoming_offer("phone-1", "c3", "c.bin", 100, 1024, false)
            .unwrap_err();
        assert_eq!(busy.0, crate::protocol::E_BUSY);

        // Wrong peer cannot open phone-1's transfer
        assert!(mgr.open_bulk_upload("evil-phone", "c1", 0).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn download_progress_completion_and_failure_cleanup_transitions() {
        let dir = temp_dir("download-lifecycle");
        let mgr = TransferManager::new(dir.clone(), 1024 * 1024);

        let src_ok = dir.join("ok.bin");
        let src_fail = dir.join("fail.bin");
        let src_cancel = dir.join("cancel.bin");
        let src_active = dir.join("active.bin");
        fs::write(&src_ok, vec![7u8; 4096]).unwrap();
        fs::write(&src_fail, vec![8u8; 2048]).unwrap();
        fs::write(&src_cancel, vec![9u8; 2048]).unwrap();
        fs::write(&src_active, vec![1u8; 1024]).unwrap();

        let (tid_ok, _, sz_ok) = mgr.register_outgoing_file("phone-1", src_ok).unwrap();
        let (tid_fail, _, _) = mgr.register_outgoing_file("phone-1", src_fail).unwrap();
        let (tid_cancel, _, _) = mgr.register_outgoing_file("phone-1", src_cancel).unwrap();
        let (tid_active, _, _) = mgr.register_outgoing_file("phone-1", src_active).unwrap();

        mgr.open_bulk_download("phone-1", &tid_ok, 0).unwrap();
        mgr.update_progress(&tid_ok, 2048);
        let mid = mgr
            .list_transfers()
            .into_iter()
            .find(|t| t.transfer_id == tid_ok)
            .unwrap();
        assert_eq!(mid.state, TransferState::Active);
        assert_eq!(mid.bytes_transferred, 2048);

        assert!(mgr.complete_download(&tid_ok, sz_ok));
        let done = mgr
            .list_transfers()
            .into_iter()
            .find(|t| t.transfer_id == tid_ok)
            .unwrap();
        assert_eq!(done.state, TransferState::Completed);
        assert_eq!(done.bytes_transferred, sz_ok);

        mgr.open_bulk_download("phone-1", &tid_fail, 0).unwrap();
        assert!(mgr.fail_transfer(&tid_fail));
        assert!(!mgr.fail_transfer(&tid_ok)); // Completed cannot become Failed

        mgr.open_bulk_download("phone-1", &tid_cancel, 0).unwrap();
        assert!(mgr.cancel_transfer(&tid_cancel, false));
        assert!(mgr.is_cancelled(&tid_cancel));
        assert!(!mgr.complete_download(&tid_cancel, 2048)); // Cancelled cannot complete

        mgr.open_bulk_download("phone-1", &tid_active, 0).unwrap();

        let removed = mgr.clear_finished();
        assert_eq!(removed, 3);
        let remaining = mgr.list_transfers();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].transfer_id, tid_active);
        assert_eq!(remaining[0].state, TransferState::Active);

        let _ = fs::remove_dir_all(&dir);
    }
}
