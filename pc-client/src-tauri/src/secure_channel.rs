use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    ChaCha20Poly1305, Nonce,
};
use hkdf::Hkdf;
use rand::rngs::OsRng;
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret};

/// Builds the server handshake transcript signed by the server's long-term Ed25519 key
/// to prove server identity and bind the server's ephemeral X25519 key to this connection.
pub fn server_handshake_transcript(
    server_device_id: &str,
    server_nonce: &[u8; 32],
    server_ephemeral_pub: &[u8; 32],
) -> Vec<u8> {
    let mut buf = Vec::with_capacity(17 + server_device_id.len() + 1 + 32 + 32);
    buf.extend_from_slice(b"ecosystem-v2-srv|");
    buf.extend_from_slice(server_device_id.as_bytes());
    buf.push(b'|');
    buf.extend_from_slice(server_nonce);
    buf.extend_from_slice(server_ephemeral_pub);
    buf
}

/// Computes the 32-byte SHA-256 channel binding hash that clients sign with Ed25519.
/// Binds client authentication to server identity, both random nonces, and both X25519 ephemeral keys,
/// preventing MITM relay attacks across connections.
pub fn compute_channel_binding(
    server_device_id: &str,
    server_ed25519_pub: &[u8; 32],
    server_nonce: &[u8; 32],
    client_nonce: &[u8; 32],
    server_x25519_pub: &[u8; 32],
    client_x25519_pub: &[u8; 32],
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"ecosystem-v2-bind|");
    hasher.update(server_device_id.as_bytes());
    hasher.update(b"|");
    hasher.update(server_ed25519_pub);
    hasher.update(server_nonce);
    hasher.update(client_nonce);
    hasher.update(server_x25519_pub);
    hasher.update(client_x25519_pub);
    hasher.finalize().into()
}

fn build_aead_nonce(counter: u64) -> Nonce {
    let mut n = [0u8; 12];
    n[4..12].copy_from_slice(&counter.to_le_bytes());
    *Nonce::from_slice(&n)
}

fn build_aead_aad(counter: u64) -> [u8; 27] {
    let mut aad = [0u8; 27];
    aad[..19].copy_from_slice(b"ecosystem-v2-frame|");
    aad[19..27].copy_from_slice(&counter.to_le_bytes());
    aad
}

/// Ephemeral X25519 keypair held during the initial handshake before key derivation.
pub struct EphemeralKeypair {
    secret: StaticSecret,
    public: X25519PublicKey,
}

impl EphemeralKeypair {
    pub fn generate() -> Self {
        let secret = StaticSecret::random_from_rng(OsRng);
        let public = X25519PublicKey::from(&secret);
        Self { secret, public }
    }

    pub fn public_bytes(&self) -> [u8; 32] {
        *self.public.as_bytes()
    }

    pub fn public_b64(&self) -> String {
        BASE64.encode(self.public.as_bytes())
    }

    /// Completes X25519 ECDH + HKDF-SHA256 directional key derivation and returns an active AEAD channel.
    pub fn derive_channel(
        self,
        is_server: bool,
        server_device_id: &str,
        server_ed25519_pub: &[u8; 32],
        server_nonce: &[u8; 32],
        client_nonce: &[u8; 32],
        peer_ephemeral_pub: &[u8; 32],
    ) -> Result<SecureChannel, String> {
        let peer_pub = X25519PublicKey::from(*peer_ephemeral_pub);
        let shared = self.secret.diffie_hellman(&peer_pub);
        let shared_bytes = shared.as_bytes();
        if shared_bytes.iter().all(|&b| b == 0) {
            return Err("Rejected low-order X25519 ephemeral key".to_string());
        }

        let (srv_pub, cli_pub) = if is_server {
            (self.public_bytes(), *peer_ephemeral_pub)
        } else {
            (*peer_ephemeral_pub, self.public_bytes())
        };

        let mut salt = [0u8; 64];
        salt[..32].copy_from_slice(server_nonce);
        salt[32..].copy_from_slice(client_nonce);

        let hk = Hkdf::<Sha256>::new(Some(&salt), shared_bytes);

        let mut c2s_info = [0u8; 17 + 64];
        c2s_info[..17].copy_from_slice(b"ecosystem-v2-c2s|");
        c2s_info[17..49].copy_from_slice(&srv_pub);
        c2s_info[49..81].copy_from_slice(&cli_pub);

        let mut s2c_info = [0u8; 17 + 64];
        s2c_info[..17].copy_from_slice(b"ecosystem-v2-s2c|");
        s2c_info[17..49].copy_from_slice(&srv_pub);
        s2c_info[49..81].copy_from_slice(&cli_pub);

        let mut c2s_key = [0u8; 32];
        let mut s2c_key = [0u8; 32];
        hk.expand(&c2s_info, &mut c2s_key)
            .map_err(|_| "HKDF c2s expand failed".to_string())?;
        hk.expand(&s2c_info, &mut s2c_key)
            .map_err(|_| "HKDF s2c expand failed".to_string())?;

        let (send_key, recv_key) = if is_server {
            (s2c_key, c2s_key)
        } else {
            (c2s_key, s2c_key)
        };

        let channel_binding = compute_channel_binding(
            server_device_id,
            server_ed25519_pub,
            server_nonce,
            client_nonce,
            &srv_pub,
            &cli_pub,
        );

        Ok(SecureChannel {
            send_cipher: ChaCha20Poly1305::new((&send_key).into()),
            recv_cipher: ChaCha20Poly1305::new((&recv_key).into()),
            send_counter: 0,
            recv_counter: 0,
            channel_binding,
        })
    }
}

/// Bidirectional ChaCha20-Poly1305 AEAD encrypted channel with strictly monotonic nonces.
pub struct SecureChannel {
    send_cipher: ChaCha20Poly1305,
    recv_cipher: ChaCha20Poly1305,
    send_counter: u64,
    recv_counter: u64,
    channel_binding: [u8; 32],
}

impl SecureChannel {
    pub fn channel_binding(&self) -> &[u8; 32] {
        &self.channel_binding
    }

    pub fn encrypt_text(&mut self, plaintext: &str) -> Result<(u64, String), String> {
        let counter = self.send_counter;
        self.send_counter = self
            .send_counter
            .checked_add(1)
            .ok_or_else(|| "AEAD send counter overflow".to_string())?;
        let nonce = build_aead_nonce(counter);
        let aad = build_aead_aad(counter);
        let ct = self
            .send_cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: plaintext.as_bytes(),
                    aad: &aad,
                },
            )
            .map_err(|_| "AEAD encryption failed".to_string())?;
        Ok((counter, BASE64.encode(ct)))
    }

    pub fn decrypt_text(&mut self, counter: u64, ciphertext_b64: &str) -> Result<String, String> {
        if counter != self.recv_counter {
            return Err(format!(
                "AEAD counter mismatch (expected {}, got {})",
                self.recv_counter, counter
            ));
        }
        let ct = BASE64
            .decode(ciphertext_b64)
            .map_err(|_| "Invalid base64 ciphertext".to_string())?;
        let nonce = build_aead_nonce(counter);
        let aad = build_aead_aad(counter);
        let pt = self
            .recv_cipher
            .decrypt(
                &nonce,
                Payload {
                    msg: &ct,
                    aad: &aad,
                },
            )
            .map_err(|_| "AEAD authentication tag verification failed".to_string())?;
        self.recv_counter = self
            .recv_counter
            .checked_add(1)
            .ok_or_else(|| "AEAD recv counter overflow".to_string())?;
        String::from_utf8(pt).map_err(|_| "Decrypted frame is not valid UTF-8".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x25519_hkdf_chacha20poly1305_roundtrip_and_replay_protection() {
        let srv_eph = EphemeralKeypair::generate();
        let cli_eph = EphemeralKeypair::generate();
        let srv_pub = srv_eph.public_bytes();
        let cli_pub = cli_eph.public_bytes();
        let srv_ed_pub = [7u8; 32];
        let srv_nonce = [1u8; 32];
        let cli_nonce = [2u8; 32];

        let mut server_ch = srv_eph
            .derive_channel(true, "pc-1", &srv_ed_pub, &srv_nonce, &cli_nonce, &cli_pub)
            .unwrap();
        let mut client_ch = cli_eph
            .derive_channel(false, "pc-1", &srv_ed_pub, &srv_nonce, &cli_nonce, &srv_pub)
            .unwrap();

        assert_eq!(server_ch.channel_binding(), client_ch.channel_binding());

        let (c0, ct0) = client_ch.encrypt_text("secret pin 123456").unwrap();
        assert_eq!(c0, 0);
        assert_eq!(
            server_ch.decrypt_text(c0, &ct0).unwrap(),
            "secret pin 123456"
        );

        // Replay of counter 0 MUST fail
        assert!(server_ch.decrypt_text(c0, &ct0).is_err());

        // Reverse direction works independently
        let (s0, sct0) = server_ch.encrypt_text("session token xyz").unwrap();
        assert_eq!(client_ch.decrypt_text(s0, &sct0).unwrap(), "session token xyz");

        // Tampered ciphertext MUST fail authentication tag check
        let (c1, ct1) = client_ch.encrypt_text("clipboard secret").unwrap();
        let mut raw = BASE64.decode(&ct1).unwrap();
        raw[0] ^= 0xFF;
        assert!(server_ch.decrypt_text(c1, &BASE64.encode(raw)).is_err());
    }
}
